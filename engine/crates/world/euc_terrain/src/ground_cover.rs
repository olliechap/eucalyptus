//! Ground cover scattered at run time (TERR-09): grass and small plants that are not cooked or
//! stored, but grown again wherever the camera is, from the cooked tile, the world's
//! `GroundCover` rules and the world seed.
//!
//! What grows must be the same on every machine and GPU (the module spec's competitive
//! fairness row: grass that hides a player exists on every client), so every decision here is
//! made in integers: positions and heights in 1/1024 m, layer weights, slopes and curve factors
//! in fixed point, and 32-bit hashes. `euc_terrain_render`'s compute pass runs the same
//! arithmetic in WGSL over the same words ([`GroundCoverTile::words`],
//! [`GroundCoverRules::rule_words`]), and [`scatter_ground_cover`] is its CPU twin: the two give
//! the same instances bit for bit.
//!
//! The ground is cut into **chunks** of [`GROUND_COVER_CHUNK_M`], counted from the world's
//! minimum corner; a leaf cell is a whole number of them. Every chunk is scattered from one
//! toroidal blue-noise point tile ([`GroundCoverPoints`]), so the spacing holds across chunk
//! edges; chunks differ by their hashes. Each point keeps at most one rule's plant: one 16-bit
//! draw is compared with the running sum of the rules' chances there, so rules share points and
//! never stack.
//!
//! A rule can keep plants off roads, rivers, paths or rails, or grow them along one, by its
//! spline-distance curve (TERR-19): the tile view carries each sample's distance to the nearest
//! spline edge of each kind, in quarter metres up to [`MAX_GROUND_COVER_SPLINE_M`], computed on
//! the CPU from [`GroundCoverSplines`] and uploaded like the slopes.

use std::sync::OnceLock;

use euc_math::det::soft;
use euc_math::{mix64, DVec3, Vec3, WorldPos};
use euc_world::{CellId, GridDesc};

use crate::{
    DensityCurve, FoliageTier, FoliageType, HeightfieldTile, ScatterRule, SplineKind, TerrainError,
    MAX_CURVE_POINTS, MAX_TILE_LAYERS, TILE_RESOLUTION,
};

/// The side of a chunk, in metres.
pub const GROUND_COVER_CHUNK_M: f64 = 64.0;
/// Positions and heights are stored in this many units a metre.
pub const GROUND_COVER_FIXED: i32 = 1024;
/// Most ground-cover rules a world can have.
pub const MAX_GROUND_COVER_RULES: usize = 16;
/// Most layers one ground-cover rule can list.
pub const MAX_GROUND_COVER_RULE_LAYERS: usize = 4;
/// The farthest a ground-cover rule reads spline distance, in metres: a sample keeps its
/// distance to each kind of spline in a byte of quarter metres. A rule's spline-distance curve
/// must end by then.
pub const MAX_GROUND_COVER_SPLINE_M: f32 = 63.75;

/// A chunk's side in fixed units: 65,536, so an offset in a chunk is a `u16`.
const CHUNK_Q: u32 = 65_536;
/// Quads a side of a tile the scatter reads.
const QUADS: usize = TILE_RESOLUTION as usize - 1;
const SAMPLES: usize = TILE_RESOLUTION as usize;
/// A factor of 1 in curve units (Q15).
const ONE: i32 = 32_768;
/// The hole bit of a quad word's low half.
const HOLE_BIT: u32 = 1 << 15;

// ---------- Hashing ----------

/// The 32-bit finaliser of MurmurHash3: what both scatters hash with.
#[inline]
pub(crate) fn fmix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// `a` combined with `b`.
#[inline]
pub(crate) fn hash2(a: u32, b: u32) -> u32 {
    fmix32(a ^ fmix32(b.wrapping_add(0x9e37_79b9)))
}

fn fold(seed: u64) -> u32 {
    let m = mix64(seed);
    (m ^ (m >> 32)) as u32
}

// ---------- The point tile ----------

/// The toroidal blue-noise point tile every chunk is scattered from: about 15,000 points over
/// 64 m, none nearer than [`GroundCoverPoints::min_spacing_q`] to another even across the
/// tile's wrap. Made once, by Bridson's method in integers from a fixed seed, so it is the same
/// on every machine.
#[derive(Debug)]
pub struct GroundCoverPoints {
    points: Vec<[u16; 2]>,
}

/// The least distance between two points, in 1/1024 m (0.4 m).
const POINT_SPACING_Q: u32 = 410;
/// The acceleration grid's cell: 0.25 m, at most one point a cell (below spacing / √2).
const GRID_CELL_Q: u32 = 256;
const GRID_SIDE: usize = (CHUNK_Q / GRID_CELL_Q) as usize;
/// Candidates tried around an active point before it retires.
const BRIDSON_TRIES: u32 = 30;
const POINT_SEED: u64 = 0x6772_6f75_6e64_636f;

impl GroundCoverPoints {
    /// The tile, built on first use.
    pub fn get() -> &'static GroundCoverPoints {
        static POINTS: OnceLock<GroundCoverPoints> = OnceLock::new();
        POINTS.get_or_init(GroundCoverPoints::build)
    }

    /// `[x, z]` in 1/1024 m from the chunk's minimum corner, in the order they were made (a
    /// point's index is its id in the hashes).
    pub fn points(&self) -> &[[u16; 2]] {
        &self.points
    }

    /// Points a square metre.
    pub fn per_m2(&self) -> f64 {
        self.points.len() as f64 / (GROUND_COVER_CHUNK_M * GROUND_COVER_CHUNK_M)
    }

    /// The least distance between two points, in 1/1024 m.
    pub fn min_spacing_q(&self) -> u32 {
        POINT_SPACING_Q
    }

    fn build() -> GroundCoverPoints {
        let r2 = u64::from(POINT_SPACING_Q).pow(2);
        let mut grid = vec![u32::MAX; GRID_SIDE * GRID_SIDE];
        let mut points: Vec<[u16; 2]> = Vec::new();
        let mut active: Vec<u32> = Vec::new();
        let cell_of = |p: [u16; 2]| {
            (p[1] as usize / GRID_CELL_Q as usize) * GRID_SIDE
                + p[0] as usize / GRID_CELL_Q as usize
        };
        let fits = |grid: &[u32], points: &[[u16; 2]], p: [u16; 2]| {
            let (gx, gz) = (
                (p[0] as u32 / GRID_CELL_Q) as i32,
                (p[1] as u32 / GRID_CELL_Q) as i32,
            );
            for dz in -2..=2 {
                for dx in -2..=2 {
                    let cx = (gx + dx).rem_euclid(GRID_SIDE as i32) as usize;
                    let cz = (gz + dz).rem_euclid(GRID_SIDE as i32) as usize;
                    let other = grid[cz * GRID_SIDE + cx];
                    if other != u32::MAX && torus_d2(points[other as usize], p) < r2 {
                        return false;
                    }
                }
            }
            true
        };
        let mut draw = 0u64;
        let mut next = || {
            draw += 1;
            mix64(POINT_SEED ^ mix64(draw))
        };
        let first = next();
        let p = [first as u16, (first >> 16) as u16];
        grid[cell_of(p)] = 0;
        points.push(p);
        active.push(0);
        let span = u64::from(POINT_SPACING_Q) * 4 + 1;
        while !active.is_empty() {
            let pick = (next() % active.len() as u64) as usize;
            let base = points[active[pick] as usize];
            let mut placed = false;
            for _ in 0..BRIDSON_TRIES {
                let h = next();
                let dx = ((h & 0xffff_ffff) % span) as i64 - i64::from(POINT_SPACING_Q) * 2;
                let dz = ((h >> 32) % span) as i64 - i64::from(POINT_SPACING_Q) * 2;
                let d2 = (dx * dx + dz * dz) as u64;
                if d2 < r2 || d2 > 4 * r2 {
                    continue;
                }
                let c = [
                    (i64::from(base[0]) + dx).rem_euclid(i64::from(CHUNK_Q)) as u16,
                    (i64::from(base[1]) + dz).rem_euclid(i64::from(CHUNK_Q)) as u16,
                ];
                if grid[cell_of(c)] != u32::MAX || !fits(&grid, &points, c) {
                    continue;
                }
                let id = points.len() as u32;
                grid[cell_of(c)] = id;
                points.push(c);
                active.push(id);
                placed = true;
                break;
            }
            if !placed {
                active.swap_remove(pick);
            }
        }
        GroundCoverPoints { points }
    }
}

/// Squared distance between two points of the tile across its wrap, in (1/1024 m)².
fn torus_d2(a: [u16; 2], b: [u16; 2]) -> u64 {
    let d = |a: u16, b: u16| i64::from(a.wrapping_sub(b) as i16);
    let (dx, dz) = (d(a[0], b[0]), d(a[1], b[1]));
    (dx * dx + dz * dz) as u64
}

// ---------- Chunks ----------

/// A chunk of [`GROUND_COVER_CHUNK_M`] on a side, `(x, z)` counted from the world's minimum
/// corner along world X and Z.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct GroundCoverChunk {
    pub x: u32,
    pub z: u32,
}

/// Chunks a side of a leaf cell, when the leaf is a whole number of them.
fn chunks_per_cell(grid: &GridDesc) -> Option<u32> {
    let n = grid.leaf_size_m / GROUND_COVER_CHUNK_M;
    (n >= 1.0 && n.fract() == 0.0 && n <= 1024.0).then_some(n as u32)
}

impl GroundCoverChunk {
    /// The leaf cell (slab 0) the chunk is part of.
    pub fn cell(self, grid: &GridDesc) -> CellId {
        let n = chunks_per_cell(grid).unwrap_or(1);
        CellId::new(0, self.x / n, self.z / n, 0).unwrap_or(CellId::from_bits(0))
    }

    /// The chunk's minimum corner, at height 0.
    pub fn min_corner(self, grid: &GridDesc) -> WorldPos {
        WorldPos(DVec3::new(
            f64::from(self.x) * GROUND_COVER_CHUNK_M - grid.world_half_extent_m,
            0.0,
            f64::from(self.z) * GROUND_COVER_CHUNK_M - grid.world_half_extent_m,
        ))
    }

    /// The chunk's minimum corner in its cell, in 1/1024 m along X and Z; `None` when the
    /// grid's leaf is not a whole number of chunks.
    pub fn offset_in_cell(self, grid: &GridDesc) -> Option<[u32; 2]> {
        let n = chunks_per_cell(grid)?;
        Some([(self.x % n) * CHUNK_Q, (self.z % n) * CHUNK_Q])
    }

    /// The chunk that holds `pos` (clamped into the world).
    pub fn containing(pos: WorldPos, grid: &GridDesc) -> GroundCoverChunk {
        let last = (grid.world_half_extent_m * 2.0 / GROUND_COVER_CHUNK_M) as i64 - 1;
        let index = |v: f64| {
            (((v + grid.world_half_extent_m) / GROUND_COVER_CHUNK_M).floor() as i64).clamp(0, last)
                as u32
        };
        GroundCoverChunk {
            x: index(pos.0.x),
            z: index(pos.0.z),
        }
    }
}

// ---------- The tile view ----------

// ---------- Splines ----------

/// A road, river, path or rail as ground cover measures distance from it: its centre line on
/// the ground and its half width, straight between points. Made from the cook's road curves
/// (`euc_terrain_cook::ground_cover_splines`) or by a game.
#[derive(Clone, PartialEq, Debug)]
pub struct GroundCoverSpline {
    pub kind: SplineKind,
    /// World X and Z of each point of the centre line.
    pub points: Vec<[f64; 2]>,
    /// Half the width at each point, in metres: distance is measured from the edge.
    pub half_widths_m: Vec<f32>,
}

/// The splines a world's ground cover measures distance from.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct GroundCoverSplines {
    splines: Vec<GroundCoverSpline>,
    /// Each spline's box on the ground grown by its widest half width: min X, min Z, max X,
    /// max Z.
    bounds: Vec<[f64; 4]>,
}

impl GroundCoverSplines {
    /// Refuses a spline with no points, a half width for each point missing, or a point or
    /// half width that is not finite (or a half width below 0).
    pub fn new(splines: Vec<GroundCoverSpline>) -> Result<GroundCoverSplines, TerrainError> {
        let bad = TerrainError::BadFoliage;
        let mut bounds = Vec::with_capacity(splines.len());
        for spline in &splines {
            if spline.points.is_empty() || spline.points.len() != spline.half_widths_m.len() {
                return Err(bad(
                    "a ground-cover spline needs a half width for each of its points",
                ));
            }
            if spline.points.iter().flatten().any(|v| !v.is_finite())
                || spline
                    .half_widths_m
                    .iter()
                    .any(|h| !(h.is_finite() && *h >= 0.0))
            {
                return Err(bad(
                    "a ground-cover spline's point or half width is not finite",
                ));
            }
            let wide = spline
                .half_widths_m
                .iter()
                .fold(0.0f64, |m, h| m.max(f64::from(*h)));
            let mut b = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for p in &spline.points {
                b = [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ];
            }
            bounds.push([b[0] - wide, b[1] - wide, b[2] + wide, b[3] + wide]);
        }
        Ok(GroundCoverSplines { splines, bounds })
    }

    pub fn len(&self) -> usize {
        self.splines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.splines.is_empty()
    }

    pub fn splines(&self) -> &[GroundCoverSpline] {
        &self.splines
    }

    /// Writes into `out` (`n * n` words, `n` samples a side from `(x0, z0)`, `spacing` apart)
    /// each sample's distance to the nearest edge of each kind, a byte a kind (road, river,
    /// path, rail from the low byte), in quarter metres, 255 for [`MAX_GROUND_COVER_SPLINE_M`]
    /// or more. Only `f64` add, multiply, divide, round and square root are used, so every
    /// machine writes the same words.
    fn distances(&self, x0: f64, z0: f64, spacing: f64, n: usize, out: &mut [u32]) {
        out.fill(u32::MAX);
        let reach = f64::from(MAX_GROUND_COVER_SPLINE_M);
        let last = (n - 1) as f64;
        let (x1, z1) = (x0 + spacing * last, z0 + spacing * last);
        for (spline, b) in self.splines.iter().zip(&self.bounds) {
            if b[0] - reach > x1 || b[2] + reach < x0 || b[1] - reach > z1 || b[3] + reach < z0 {
                continue;
            }
            let shift = 8 * kind_index(spline.kind);
            let points = &spline.points;
            let segments = points.len().max(2) - 1;
            for k in 0..segments {
                let (a, ha) = (points[k], f64::from(spline.half_widths_m[k]));
                let (c, hc) = if points.len() > 1 {
                    (points[k + 1], f64::from(spline.half_widths_m[k + 1]))
                } else {
                    (a, ha)
                };
                let grow = reach + ha.max(hc);
                let range = |lo: f64, hi: f64, origin: f64| {
                    let i0 = ((lo - grow - origin) / spacing).ceil().clamp(0.0, last) as usize;
                    let i1 = ((hi + grow - origin) / spacing).floor().clamp(-1.0, last);
                    (i0, i1)
                };
                let (i0, i1) = range(a[0].min(c[0]), a[0].max(c[0]), x0);
                let (j0, j1) = range(a[1].min(c[1]), a[1].max(c[1]), z0);
                if i1 < 0.0 || j1 < 0.0 {
                    continue;
                }
                let (dx, dz) = (c[0] - a[0], c[1] - a[1]);
                let len2 = dx * dx + dz * dz;
                for j in j0..=j1 as usize {
                    let z = z0 + spacing * j as f64;
                    for i in i0..=i1 as usize {
                        let x = x0 + spacing * i as f64;
                        let t = if len2 > 0.0 {
                            (((x - a[0]) * dx + (z - a[1]) * dz) / len2).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let (px, pz) = (x - (a[0] + dx * t), z - (a[1] + dz * t));
                        let edge = (px * px + pz * pz).sqrt() - (ha + (hc - ha) * t);
                        let q = (edge.max(0.0) * 4.0).round().min(255.0) as u32;
                        let word = &mut out[j * n + i];
                        if q < (*word >> shift) & 255 {
                            *word = *word & !(255 << shift) | q << shift;
                        }
                    }
                }
            }
        }
    }
}

/// A spline kind's byte in a distance word.
fn kind_index(kind: SplineKind) -> u32 {
    match kind {
        SplineKind::Road => 0,
        SplineKind::River => 1,
        SplineKind::Path => 2,
        SplineKind::Rail => 3,
    }
}

/// A leaf tile as the scatter reads it: plain `u32` words that the GPU is given as they are.
///
/// [`GroundCoverTile::words`] holds the 129² heights two a word (low half first), then the two
/// weight planes a sample a word (slot `4p + k` in byte `k` of plane `p`), then a word per quad:
/// the slope of its lower triangle (the one with sample `(i, j)`) in 1/128 degree in the low
/// half, with bit 15 set over a hole, and of its upper triangle in the high half.
/// [`GroundCoverTile::params`] is `[height base in 1/1024 m (i32), height shift, sample spacing
/// in 1/1024 m, layer ids of slots 0 to 3, of slots 4 to 7 (a byte each, 255 for none), 0, 0,
/// 0]`: a height of `q` steps is `base + (q · 1024 >> shift)` in 1/1024 m.
#[derive(Clone, PartialEq, Debug)]
pub struct GroundCoverTile {
    cell: CellId,
    params: [u32; 8],
    words: Vec<u32>,
}

const HEIGHT_WORDS: usize = SAMPLES * SAMPLES / 2 + 1;
const WEIGHT_WORDS: usize = 2 * SAMPLES * SAMPLES;
const QUAD_WORDS: usize = QUADS * QUADS;
const SPLINE_WORDS: usize = SAMPLES * SAMPLES;

impl GroundCoverTile {
    /// Words a tile view holds.
    pub const WORDS: usize = HEIGHT_WORDS + WEIGHT_WORDS + QUAD_WORDS + SPLINE_WORDS;
    /// Where the weights start in [`GroundCoverTile::words`].
    pub const WEIGHTS_AT: usize = HEIGHT_WORDS;
    /// Where the quads start.
    pub const QUADS_AT: usize = HEIGHT_WORDS + WEIGHT_WORDS;
    /// Where the spline distances start: a word a sample, a byte a spline kind (TERR-19).
    pub const SPLINES_AT: usize = HEIGHT_WORDS + WEIGHT_WORDS + QUAD_WORDS;

    /// The view of `tile`. Only 129² tiles whose sample spacing is a whole number of 1/1024 m,
    /// in a grid whose leaf is a whole number of chunks, are taken.
    pub fn new(tile: &HeightfieldTile, grid: &GridDesc) -> Result<GroundCoverTile, TerrainError> {
        let bad = TerrainError::BadTile;
        if tile.resolution() != TILE_RESOLUTION {
            return Err(bad("ground cover reads 129 by 129 tiles only"));
        }
        if chunks_per_cell(grid).is_none() {
            return Err(bad("the grid's leaf is not a whole number of 64 m chunks"));
        }
        let spacing_q = f64::from(tile.spacing_m()) * f64::from(GROUND_COVER_FIXED);
        if spacing_q.fract() != 0.0 || !(1.0..=1_048_576.0).contains(&spacing_q) {
            return Err(bad("a tile's spacing is not a whole number of 1/1024 m"));
        }
        if (spacing_q * QUADS as f64 - grid.leaf_size_m * f64::from(GROUND_COVER_FIXED)).abs() > 0.5
        {
            return Err(bad("a tile does not span its leaf cell"));
        }
        // Height steps are 2^e m with e in -10..=0, so the shift is 0..=10.
        let shift = (-i32::from(tile.height_scale_log2())).clamp(0, 10) as u32;
        let base = i64::from(tile.height_offset_steps()) << (10 - shift);
        let base = i32::try_from(base).map_err(|_| bad("a tile's height is out of range"))?;

        let heights = tile.heights();
        let mut words = Vec::with_capacity(Self::WORDS);
        for pair in heights.chunks(2) {
            let hi = pair.get(1).copied().unwrap_or(0);
            words.push(u32::from(pair[0]) | u32::from(hi) << 16);
        }
        words.resize(HEIGHT_WORDS, 0);
        for plane in 0..2 {
            words.extend(tile.weights(plane).iter().map(|w| u32::from_le_bytes(*w)));
        }
        let scale = tile.height_scale_m();
        let spacing = f64::from(tile.spacing_m());
        let h = |i: usize, j: usize| f64::from(heights[j * SAMPLES + i]) * scale;
        let slope = |rise_x: f64, rise_z: f64| {
            let grade = (rise_x * rise_x + rise_z * rise_z).sqrt() / spacing;
            let degrees = soft::atan2_64(grade, 1.0).to_degrees();
            (degrees * 128.0).round().clamp(0.0, 11_520.0) as u32
        };
        for j in 0..QUADS {
            for i in 0..QUADS {
                let (h00, h10, h01, h11) = (h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1));
                let lower = slope(h10 - h00, h01 - h00);
                let upper = slope(h11 - h01, h11 - h10);
                let hole = if tile.is_hole(i as u16, j as u16) {
                    HOLE_BIT
                } else {
                    0
                };
                words.push(lower | hole | upper << 16);
            }
        }
        // No splines: every sample is far from all of them.
        words.resize(Self::WORDS, u32::MAX);
        let ids = tile.layer_ids();
        let slot = |k: usize| ids.get(k).map_or(255u32, |id| u32::from(id.0.min(254)));
        let packed = |from: usize| (0..4).fold(0u32, |w, k| w | slot(from + k) << (8 * k));
        Ok(GroundCoverTile {
            cell: tile.cell(),
            params: [
                base as u32,
                shift,
                spacing_q as u32,
                packed(0),
                packed(4),
                0,
                0,
                0,
            ],
            words,
        })
    }

    /// The view with each sample's distance to `splines` (it starts far from every spline).
    pub fn with_splines(
        mut self,
        splines: &GroundCoverSplines,
        grid: &GridDesc,
    ) -> GroundCoverTile {
        let min = self.cell.bounds(grid).min.0;
        let spacing = f64::from(self.params[2]) / f64::from(GROUND_COVER_FIXED);
        let out = &mut self.words[Self::SPLINES_AT..];
        splines.distances(min.x, min.z, spacing, SAMPLES, out);
        self
    }

    pub fn cell(&self) -> CellId {
        self.cell
    }

    pub fn words(&self) -> &[u32] {
        &self.words
    }

    pub fn params(&self) -> [u32; 8] {
        self.params
    }

    fn height(&self, i: usize, j: usize) -> i32 {
        let k = j * SAMPLES + i;
        let word = self.words[k / 2];
        (if k.is_multiple_of(2) {
            word & 0xffff
        } else {
            word >> 16
        }) as i32
    }

    /// The weight of layer slot `slot` at sample `(i, j)`, 0 to 255.
    fn weight(&self, slot: usize, i: usize, j: usize) -> u32 {
        let word = self.words[Self::WEIGHTS_AT + (slot / 4) * SAMPLES * SAMPLES + j * SAMPLES + i];
        (word >> (8 * (slot % 4))) & 255
    }

    fn quad(&self, i: usize, j: usize) -> u32 {
        self.words[Self::QUADS_AT + j * QUADS + i]
    }

    /// The distance word of sample `(i, j)`.
    fn spline(&self, i: usize, j: usize) -> u32 {
        self.words[Self::SPLINES_AT + j * SAMPLES + i]
    }

    /// The slot of world layer `id` in this tile.
    fn slot_of(&self, id: u32) -> Option<usize> {
        (0..MAX_TILE_LAYERS).find(|&k| (self.params[3 + k / 4] >> (8 * (k % 4))) & 255 == id)
    }
}

// ---------- Integer curves ----------

/// Units of the curves' x, per measure.
const WEIGHT_UNITS: f64 = 255.0 * 1024.0;
const SLOPE_UNITS: f64 = 128.0;
const ALTITUDE_UNITS: f64 = 1024.0;
const NOISE_UNITS: f64 = 32_768.0;
/// Spline distance: quarter-metre bytes blended in 1/1024 (TERR-19).
const SPLINE_UNITS: f64 = 4.0 * 1024.0;

/// Words of a curve: its count, then up to 16 `(x, y)` pairs.
const CURVE_WORDS: usize = 1 + 2 * MAX_CURVE_POINTS;
/// Curves a rule has: four layers, slope, altitude, noise, spline distance.
const RULE_CURVES: usize = MAX_GROUND_COVER_RULE_LAYERS + 4;
const RULE_HEADER: usize = 8;
/// Words a rule takes in [`GroundCoverRules::rule_words`].
pub const GROUND_COVER_RULE_WORDS: usize = 272;
/// Words before the first rule in [`GroundCoverRules::rule_words`].
pub const GROUND_COVER_RULES_HEADER: usize = 4;
const RULE_WORDS: usize = GROUND_COVER_RULE_WORDS;
const RULES_HEADER: usize = GROUND_COVER_RULES_HEADER;

const _: () = assert!(RULE_HEADER + RULE_CURVES * CURVE_WORDS <= RULE_WORDS);

/// A density curve in integers: x in its measure's units, y in 1/32,768.
fn bake_curve(curve: &DensityCurve, units: f64, out: &mut [u32]) {
    let points = curve.points();
    out[0] = points.len() as u32;
    let mut last = i64::MIN;
    for (k, [x, y]) in points.iter().enumerate() {
        // Strictly ascending in integers too, within ±2^30.
        let xi = ((f64::from(*x) * units).round() as i64)
            .clamp(-(1 << 30), 1 << 30)
            .max(last.saturating_add(1));
        last = xi;
        out[1 + 2 * k] = xi as i32 as u32;
        out[2 + 2 * k] = (f64::from(*y) * f64::from(ONE)).round() as u32;
    }
}

/// The factor (in 1/32,768) of the curve at `words` at `x`: piecewise linear in integers,
/// held at the ends; no points is 1.
fn curve_at(words: &[u32], x: i32) -> i32 {
    let n = words[0] as usize;
    if n == 0 {
        return ONE;
    }
    let px = |k: usize| words[1 + 2 * k] as i32;
    let py = |k: usize| words[2 + 2 * k] as i32;
    if x <= px(0) {
        return py(0);
    }
    for k in 0..n - 1 {
        let (x0, x1) = (px(k), px(k + 1));
        if x < x1 {
            let mut span = (x1 - x0) as u32;
            let mut dx = (x - x0) as u32;
            while span >= 65_536 {
                span >>= 1;
                dx >>= 1;
            }
            let t = ((dx << 15) / span.max(1)) as i32;
            return py(k) + (((py(k + 1) - py(k)) * t) >> 15);
        }
    }
    py(n - 1)
}

// ---------- The rules ----------

/// The world's ground-cover rules in the integer form both scatters evaluate (see the module
/// documentation). Rules of `Persistent` types are left to the cook.
#[derive(Clone, PartialEq, Debug)]
pub struct GroundCoverRules {
    world: u32,
    rules: Vec<ScatterRule>,
    density_scale: f32,
    words: Vec<u32>,
}

impl GroundCoverRules {
    /// The `GroundCover` rules of `rules`, whose types are in `types`. Refuses more than
    /// [`MAX_GROUND_COVER_RULES`] of them, one listing more than
    /// [`MAX_GROUND_COVER_RULE_LAYERS`] layers, one whose spline-distance curve goes on past
    /// [`MAX_GROUND_COVER_SPLINE_M`], a bad rule or type, and a table whose types are not at the
    /// places their ids say ([`check_foliage_table`](crate::check_foliage_table)).
    pub fn new(
        world_seed: u64,
        types: &[FoliageType],
        rules: &[ScatterRule],
    ) -> Result<GroundCoverRules, TerrainError> {
        let bad = TerrainError::BadFoliage;
        crate::check_foliage_table(types)?;
        let mut kept = Vec::new();
        for rule in rules {
            rule.validate()?;
            let Some(ty) = types.get(usize::from(rule.type_index)) else {
                return Err(bad("a rule's type is not in the type table"));
            };
            ty.validate()?;
            if ty.tier != FoliageTier::GroundCover {
                continue;
            }
            if let Some((_, curve)) = &rule.spline_distance
                && curve
                    .points()
                    .last()
                    .is_some_and(|p| p[0] > MAX_GROUND_COVER_SPLINE_M)
            {
                return Err(bad(
                    "a ground-cover rule's spline-distance curve must end by 63.75 m",
                ));
            }
            if rule.layer_weights.len() > MAX_GROUND_COVER_RULE_LAYERS {
                return Err(bad("a ground-cover rule lists more than four layers"));
            }
            kept.push(rule.clone());
        }
        if kept.len() > MAX_GROUND_COVER_RULES {
            return Err(bad("a world has more than sixteen ground-cover rules"));
        }
        let mut out = GroundCoverRules {
            world: fold(world_seed ^ 0x6763_7275_6c65_7321),
            rules: kept,
            density_scale: 1.0,
            words: Vec::new(),
        };
        out.bake();
        Ok(out)
    }

    /// Multiplies every rule's density (`foliage.groundcover_density_scale`), clamped to 0 to
    /// 2. A point keeps at most one plant, so the densest a world grows is the point tile's.
    pub fn set_density_scale(&mut self, scale: f32) {
        let scale = if scale.is_nan() {
            1.0
        } else {
            scale.clamp(0.0, 2.0)
        };
        if scale != self.density_scale {
            self.density_scale = scale;
            self.bake();
        }
    }

    pub fn density_scale(&self) -> f32 {
        self.density_scale
    }

    /// Ground-cover rules kept.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The foliage type of kept rule `rule`.
    pub fn type_index(&self, rule: usize) -> u16 {
        self.rules[rule].type_index
    }

    /// The words the GPU reads: `[rule count, world hash, 0, 0]`, then 272 words a rule:
    /// `[keep chance in 1/65,536, type | layers << 16 | has noise << 24 | has spline << 25 |
    /// spline kind << 26, seed hash, noise seed hash, noise period in 1/1024 m, listed layer ids
    /// (a byte each, 255 for none), 0, 0]` and eight curves (four layers, slope, altitude,
    /// noise, spline distance in 1/4096 m) of a count and 16 `(x, y)` pairs.
    pub fn rule_words(&self) -> Vec<u32> {
        self.words.clone()
    }

    /// The hash every point of `chunk` draws from (the GPU is given it per chunk).
    pub fn chunk_hash(&self, chunk: GroundCoverChunk) -> u32 {
        hash2(hash2(self.world, chunk.x), chunk.z)
    }

    fn bake(&mut self) {
        let per_m2 = GroundCoverPoints::get().per_m2();
        let mut words = vec![0u32; RULES_HEADER + self.rules.len() * RULE_WORDS];
        words[0] = self.rules.len() as u32;
        words[1] = self.world;
        for (r, rule) in self.rules.iter().enumerate() {
            let w = &mut words[RULES_HEADER + r * RULE_WORDS..][..RULE_WORDS];
            let chance = f64::from(rule.density_per_m2) * f64::from(self.density_scale) / per_m2;
            w[0] = (chance.clamp(0.0, 1.0) * 65_536.0).round() as u32;
            w[1] = u32::from(rule.type_index)
                | (rule.layer_weights.len() as u32) << 16
                | u32::from(rule.noise.is_some()) << 24
                | rule
                    .spline_distance
                    .as_ref()
                    .map_or(0, |(kind, _)| 1 << 25 | kind_index(*kind) << 26);
            w[2] = fold(
                u64::from(self.world)
                    ^ mix64(rule.seed ^ (u64::from(rule.type_index) << 48))
                    ^ 0x5eed,
            );
            let mut ids = u32::MAX;
            for (k, (id, curve)) in rule.layer_weights.iter().enumerate() {
                ids = ids & !(255 << (8 * k)) | u32::from(id.0.min(254)) << (8 * k);
                bake_curve(
                    curve,
                    WEIGHT_UNITS,
                    &mut w[curve_at_word(k)..][..CURVE_WORDS],
                );
            }
            w[5] = ids;
            bake_curve(
                &rule.slope_deg,
                SLOPE_UNITS,
                &mut w[curve_at_word(4)..][..CURVE_WORDS],
            );
            bake_curve(
                &rule.altitude_m,
                ALTITUDE_UNITS,
                &mut w[curve_at_word(5)..][..CURVE_WORDS],
            );
            if let Some(noise) = &rule.noise {
                w[3] = fold(u64::from(self.world) ^ mix64(noise.seed) ^ 0x0153);
                w[4] = ((f64::from(noise.scale_m) * ALTITUDE_UNITS).round() as u32).max(1);
                bake_curve(
                    &noise.curve,
                    NOISE_UNITS,
                    &mut w[curve_at_word(6)..][..CURVE_WORDS],
                );
            }
            if let Some((_, curve)) = &rule.spline_distance {
                bake_curve(
                    curve,
                    SPLINE_UNITS,
                    &mut w[curve_at_word(7)..][..CURVE_WORDS],
                );
            }
        }
        self.words = words;
    }
}

/// The first word of curve `k` in a rule.
const fn curve_at_word(k: usize) -> usize {
    RULE_HEADER + k * CURVE_WORDS
}

// ---------- Instances ----------

/// One plant, as both scatters write it: 16 bytes, the GPU's instance layout.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
#[repr(C)]
pub struct GroundCoverInstance {
    /// Offset from the chunk's minimum corner in 1/1024 m: X in the low half, Z in the high.
    pub xz: u32,
    /// World height in 1/1024 m.
    pub y: i32,
    /// The foliage type in the low half, then a yaw byte and a scale byte.
    pub kind: u32,
    /// A hash for drawing (fading, tint, sway phase).
    pub hash: u32,
}

impl GroundCoverInstance {
    /// Offset from the chunk's minimum corner at height 0, in metres (`y` is the world height).
    pub fn offset_m(&self) -> Vec3 {
        let f = 1.0 / GROUND_COVER_FIXED as f32;
        Vec3::new(
            (self.xz & 0xffff) as f32 * f,
            self.y as f32 * f,
            (self.xz >> 16) as f32 * f,
        )
    }

    pub fn type_index(&self) -> u16 {
        self.kind as u16
    }

    /// Turn about world Y, in radians, 0 to 2π.
    pub fn yaw(&self) -> f32 {
        ((self.kind >> 16) & 255) as f32 / 256.0 * std::f32::consts::TAU
    }

    /// Where between its type's least and greatest scale the plant is, 0 to 1.
    pub fn scale_t(&self) -> f32 {
        (self.kind >> 24) as f32 / 255.0
    }

    /// The four words the GPU stores.
    pub fn words(&self) -> [u32; 4] {
        [self.xz, self.y as u32, self.kind, self.hash]
    }

    pub fn from_words(w: [u32; 4]) -> GroundCoverInstance {
        GroundCoverInstance {
            xz: w[0],
            y: w[1] as i32,
            kind: w[2],
            hash: w[3],
        }
    }
}

// ---------- The scatter ----------

/// Integer value noise of the rule at `words` at the world position `(wx, wz)` in 1/1024 m
/// from the world's minimum corner (wrapping past 4,194 km), in 1/32,768 from -1 to 1.
fn value_noise(seed: u32, period_q: u32, wx: u32, wz: u32) -> i32 {
    let axis = |v: u32| {
        let cell = v / period_q;
        let mut span = period_q;
        let mut rem = v % period_q;
        while span >= 1 << 21 {
            span >>= 1;
            rem >>= 1;
        }
        let f = (rem << 10) / span;
        // Smoothstep in 1/1024.
        let s = (((f * f) >> 10) * (3072 - 2 * f)) >> 10;
        (cell, s as i32)
    };
    let (cx, sx) = axis(wx);
    let (cz, sz) = axis(wz);
    let v = |x: u32, z: u32| (hash2(hash2(seed, x), z) & 0xffff) as i32 - 32_768;
    let lerp = |a: i32, b: i32, t: i32| a + (((b - a) * t) >> 10);
    let near = lerp(v(cx, cz), v(cx.wrapping_add(1), cz), sx);
    let far = lerp(
        v(cx, cz.wrapping_add(1)),
        v(cx.wrapping_add(1), cz.wrapping_add(1)),
        sx,
    );
    lerp(near, far, sz)
}

/// Scatters `chunk` of `tile`'s cell by `rules` into `out` (cleared first), in point order.
/// The CPU twin of `euc_terrain_render`'s `foliage.scatter` pass: the same words in, the same
/// instances out, bit for bit (the GPU's are in another order). A chunk outside the tile's
/// cell grows nothing.
pub fn scatter_ground_cover(
    tile: &GroundCoverTile,
    rules: &GroundCoverRules,
    chunk: GroundCoverChunk,
    grid: &GridDesc,
    out: &mut Vec<GroundCoverInstance>,
) {
    out.clear();
    let Some(per_cell) = chunks_per_cell(grid) else {
        return;
    };
    if chunk.cell(grid) != tile.cell || rules.is_empty() {
        return;
    }
    let words = &rules.words;
    let chunk_base = rules.chunk_hash(chunk);
    let local = [
        (chunk.x % per_cell) * CHUNK_Q,
        (chunk.z % per_cell) * CHUNK_Q,
    ];
    for (index, p) in GroundCoverPoints::get().points().iter().enumerate() {
        if let Some(instance) =
            scatter_point(tile, words, chunk, chunk_base, local, index as u32, *p)
        {
            out.push(instance);
        }
    }
}

/// One point of the scatter; `local` is the chunk's corner in the cell in 1/1024 m. Kept in
/// step with `SCATTER_WGSL` in `euc_terrain_render`.
fn scatter_point(
    tile: &GroundCoverTile,
    words: &[u32],
    chunk: GroundCoverChunk,
    chunk_base: u32,
    local: [u32; 2],
    index: u32,
    p: [u16; 2],
) -> Option<GroundCoverInstance> {
    let spacing = tile.params[2];
    let (lx, lz) = (local[0] + u32::from(p[0]), local[1] + u32::from(p[1]));
    let (qi, qj) = ((lx / spacing) as usize, (lz / spacing) as usize);
    if qi >= QUADS || qj >= QUADS {
        return None;
    }
    let fx = ((lx % spacing) << 10) / spacing;
    let fz = ((lz % spacing) << 10) / spacing;
    let quad = tile.quad(qi, qj);
    if quad & HOLE_BIT != 0 {
        return None;
    }
    let h = |i: usize, j: usize| tile.height(i, j);
    let (fxi, fzi) = (fx as i32, fz as i32);
    let (hq, slope) = if fx + fz <= 1024 {
        let h00 = h(qi, qj);
        (
            h00 * 1024 + fxi * (h(qi + 1, qj) - h00) + fzi * (h(qi, qj + 1) - h00),
            quad & 0x7fff,
        )
    } else {
        let h11 = h(qi + 1, qj + 1);
        (
            h11 * 1024
                - (1024 - fxi) * (h11 - h(qi, qj + 1))
                - (1024 - fzi) * (h11 - h(qi + 1, qj)),
            quad >> 16,
        )
    };
    let y = (tile.params[0] as i32).wrapping_add(hq >> tile.params[1]);

    let draw = hash2(chunk_base, index);
    let u = draw & 0xffff;
    let world_x = chunk.x.wrapping_mul(CHUNK_Q).wrapping_add(u32::from(p[0]));
    let world_z = chunk.z.wrapping_mul(CHUNK_Q).wrapping_add(u32::from(p[1]));
    let weight = |slot: usize| {
        let w = |i: usize, j: usize| tile.weight(slot, i, j);
        let a = w(qi, qj) * (1024 - fx) + w(qi + 1, qj) * fx;
        let b = w(qi, qj + 1) * (1024 - fx) + w(qi + 1, qj + 1) * fx;
        ((a * (1024 - fz) + b * fz) >> 10) as i32
    };
    let mut sum = 0u32;
    for r in 0..words[0] as usize {
        let w = &words[RULES_HEADER + r * RULE_WORDS..][..RULE_WORDS];
        let curve = |k: usize| &w[curve_at_word(k)..][..CURVE_WORDS];
        let mut chance = w[0];
        let layers = ((w[1] >> 16) & 255) as usize;
        if layers > 0 {
            let mut best = 0;
            for k in 0..layers {
                let id = (w[5] >> (8 * k)) & 255;
                let wq = tile.slot_of(id).map_or(0, weight);
                best = best.max(curve_at(curve(k), wq));
            }
            chance = (chance * best as u32) >> 15;
        }
        chance = (chance * curve_at(curve(4), slope as i32) as u32) >> 15;
        chance = (chance * curve_at(curve(5), y) as u32) >> 15;
        if (w[1] >> 24) & 1 != 0 {
            let n = value_noise(w[3], w[4], world_x, world_z);
            chance = (chance * curve_at(curve(6), n) as u32) >> 15;
        }
        if (w[1] >> 25) & 1 != 0 {
            let shift = 8 * ((w[1] >> 26) & 3);
            let s = |i: usize, j: usize| (tile.spline(i, j) >> shift) & 255;
            let a = s(qi, qj) * (1024 - fx) + s(qi + 1, qj) * fx;
            let b = s(qi, qj + 1) * (1024 - fx) + s(qi + 1, qj + 1) * fx;
            let d = ((a * (1024 - fz) + b * fz) >> 10) as i32;
            chance = (chance * curve_at(curve(7), d) as u32) >> 15;
        }
        sum += chance;
        if u < sum {
            let look = hash2(draw, w[2]);
            return Some(GroundCoverInstance {
                xz: u32::from(p[0]) | u32::from(p[1]) << 16,
                y,
                kind: (w[1] & 0xffff) | (look & 0xffff_0000),
                hash: hash2(look, 0x51ed),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FoliageTier, ScatterNoise, SplineKind, TerrainLayerId, TileParts};
    use euc_math::OctNormal16;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    /// The tile of cell (cx, cz) with heights from `height(i, j)` in metres (steps of 1/32 m
    /// from 64 m below 0), weights from `weights(i, j)` for slots 0 and 1, and holes.
    fn tile(
        cx: u32,
        cz: u32,
        height: impl Fn(usize, usize) -> f64,
        weights: impl Fn(usize, usize) -> [u8; 2],
        hole: impl Fn(usize, usize) -> bool,
    ) -> HeightfieldTile {
        let n = SAMPLES;
        let mut heights = Vec::new();
        let mut planes = vec![[0u8; 4]; 2 * n * n];
        for j in 0..n {
            for i in 0..n {
                heights.push(((height(i, j) + 64.0) * 32.0).round() as u16);
                let w = weights(i, j);
                planes[j * n + i] = [w[0], w[1], 0, 0];
            }
        }
        let mut holes = vec![0u8; QUADS * QUADS / 8];
        for j in 0..QUADS {
            for i in 0..QUADS {
                if hole(i, j) {
                    holes[(j * QUADS + i) / 8] |= 1 << ((j * QUADS + i) % 8);
                }
            }
        }
        HeightfieldTile::new(TileParts {
            cell: CellId::new(0, cx, cz, 0).unwrap(),
            resolution: TILE_RESOLUTION,
            spacing_m: 1.0,
            height_scale_log2: -5,
            height_offset_steps: -64 * 32,
            heights,
            normals: vec![OctNormal16::encode(Vec3::Y); n * n],
            weights: planes,
            layer_ids: vec![TerrainLayerId(3), TerrainLayerId(5)],
            holes,
            quad_material: vec![0; QUADS * QUADS],
        })
        .unwrap()
    }

    fn flat() -> HeightfieldTile {
        tile(2, 3, |_, _| 0.0, |_, _| [255, 0], |_, _| false)
    }

    fn grass(id: u16) -> FoliageType {
        FoliageType::new(id, "grass", FoliageTier::GroundCover, 0.25)
    }

    fn rules(rules: Vec<ScatterRule>) -> GroundCoverRules {
        GroundCoverRules::new(7, &[grass(0), grass(1), grass(2)], &rules).unwrap()
    }

    /// The chunks of cell (2, 3).
    fn chunks() -> [GroundCoverChunk; 4] {
        [(4, 6), (5, 6), (4, 7), (5, 7)].map(|(x, z)| GroundCoverChunk { x, z })
    }

    fn count(tile: &HeightfieldTile, rules: &GroundCoverRules) -> usize {
        let view = GroundCoverTile::new(tile, &grid()).unwrap();
        let mut out = Vec::new();
        chunks()
            .iter()
            .map(|&c| {
                scatter_ground_cover(&view, rules, c, &grid(), &mut out);
                out.len()
            })
            .sum()
    }

    fn points() -> f64 {
        GroundCoverPoints::get().points().len() as f64
    }

    #[test]
    fn the_point_tile_is_blue_noise_and_fixed() {
        let tile = GroundCoverPoints::get();
        let pts = tile.points();
        assert!(
            (14_000..=18_000).contains(&pts.len()),
            "{} points",
            pts.len()
        );
        let r2 = u64::from(tile.min_spacing_q()).pow(2);
        // No two points nearer than the spacing, across the wrap too (checked on a grid).
        let mut buckets = vec![Vec::new(); 64 * 64];
        for (k, p) in pts.iter().enumerate() {
            buckets[(p[1] as usize >> 10) * 64 + (p[0] as usize >> 10)].push(k);
        }
        for (k, p) in pts.iter().enumerate() {
            let (bx, bz) = ((p[0] >> 10) as i32, (p[1] >> 10) as i32);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let b = ((bz + dz).rem_euclid(64) * 64 + (bx + dx).rem_euclid(64)) as usize;
                    for &o in &buckets[b] {
                        assert!(o == k || torus_d2(pts[o], *p) >= r2, "{k} and {o}");
                    }
                }
            }
        }
        // Every 1 m square holds a point: no gaps.
        assert!(buckets.iter().all(|b| !b.is_empty()));
        // The tile is the same on every machine: its checksum is held here.
        let sum = pts.iter().fold(0u32, |h, p| {
            hash2(h, u32::from(p[0]) | u32::from(p[1]) << 16)
        });
        assert_eq!((pts.len(), sum), (POINTS_COUNT, POINTS_CHECKSUM));
    }

    const POINTS_COUNT: usize = 15_244;
    const POINTS_CHECKSUM: u32 = 2_998_570_070;

    #[test]
    fn integer_curves_follow_their_density_curves() {
        let curves = [
            DensityCurve::one(),
            DensityCurve::falling(10.0, 30.0).unwrap(),
            DensityCurve::new(vec![[-0.5, 0.2], [0.0, 1.0], [0.25, 0.0], [0.9, 0.7]]).unwrap(),
            DensityCurve::new(vec![[-200.0, 0.0], [1500.0, 1.0]]).unwrap(),
        ];
        for (curve, units) in curves
            .iter()
            .zip([1.0, SLOPE_UNITS, NOISE_UNITS, ALTITUDE_UNITS])
        {
            let mut words = [0u32; CURVE_WORDS];
            bake_curve(curve, units, &mut words);
            for k in -400..=400 {
                let x = k as f64
                    * match units as i64 {
                        1 => 1.0,
                        128 => 0.1,
                        32_768 => 0.0025,
                        _ => 5.0,
                    };
                let got = curve_at(&words, (x * units).round() as i32) as f64 / 32_768.0;
                let want = f64::from(curve.at(x as f32));
                assert!((got - want).abs() < 2e-4, "{x}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn density_follows_the_layer_weights() {
        // Slot 0 (layer 3) weight runs 0 to 255 across X; slot 1 (layer 5) is 0.
        let ramp = tile(
            2,
            3,
            |_, _| 0.0,
            |i, _| [(i * 255 / 128) as u8, 0],
            |_, _| false,
        );
        let per_m2 = GroundCoverPoints::get().per_m2() as f32;
        let mut rule = ScatterRule::new(0, per_m2 * 0.5, 1);
        rule.layer_weights = vec![(TerrainLayerId(3), DensityCurve::rising(0.0, 1.0).unwrap())];
        let rules = rules(vec![rule.clone()]);
        // The mean weight over the cell is a half: a quarter of the points.
        let got = count(&ramp, &rules) as f64 / (4.0 * points());
        assert!((got - 0.25).abs() < 0.01, "{got}");
        // A layer the tile lacks reads weight 0.
        rule.layer_weights = vec![(TerrainLayerId(9), DensityCurve::rising(0.0, 1.0).unwrap())];
        assert_eq!(count(&ramp, &self::rules(vec![rule])), 0);
        // With no curves, the chance is the density over the points' density.
        let plain = self::rules(vec![ScatterRule::new(1, per_m2 * 0.3, 2)]);
        let got = count(&flat(), &plain) as f64 / (4.0 * points());
        assert!((got - 0.3).abs() < 0.01, "{got}");
    }

    #[test]
    fn slope_and_altitude_shape_ground_cover() {
        // A ridge: flat below x = 64, then rising 1 m a metre (45 degrees).
        let ridge = tile(
            2,
            3,
            |i, _| if i < 64 { 0.0 } else { (i - 64) as f64 },
            |_, _| [255, 0],
            |_, _| false,
        );
        let view = GroundCoverTile::new(&ridge, &grid()).unwrap();
        let mut rule = ScatterRule::new(0, 100.0, 3);
        rule.slope_deg = DensityCurve::falling(20.0, 30.0).unwrap();
        let steep_free = rules(vec![rule.clone()]);
        let mut out = Vec::new();
        for c in chunks() {
            scatter_ground_cover(&view, &steep_free, c, &grid(), &mut out);
            // Only on the flat half (x < 64 m in the cell).
            let west = c.x % 2 == 0;
            assert_eq!(out.is_empty(), !west, "{c:?}");
        }
        // Altitude: none above 10 m.
        rule.slope_deg = DensityCurve::one();
        rule.altitude_m = DensityCurve::falling(9.99, 10.0).unwrap();
        let low = rules(vec![rule]);
        for c in chunks() {
            scatter_ground_cover(&view, &low, c, &grid(), &mut out);
            assert!(!out.is_empty());
            assert!(out.iter().all(|i| i.y <= 10 * 1024), "{c:?}");
            let local_x =
                |i: &GroundCoverInstance| (c.x % 2) as f64 * 64.0 + (i.xz & 0xffff) as f64 / 1024.0;
            assert!(out.iter().all(|i| local_x(i) <= 74.01));
        }
    }

    #[test]
    fn noise_is_continuous_across_chunk_edges() {
        let mut rule = ScatterRule::new(0, 100.0, 4);
        rule.noise = Some(ScatterNoise {
            seed: 11,
            scale_m: 9.5,
            curve: DensityCurve::rising(-0.1, 0.1).unwrap(),
        });
        let rules = rules(vec![rule]);
        let w = rules.rule_words();
        let r = &w[RULES_HEADER..];
        // Step along X across a chunk edge 1 mm at a time: the noise moves little each step.
        let mut last = value_noise(r[3], r[4], 4 * CHUNK_Q - 3000, 70_000);
        let mut seen = (i32::MAX, i32::MIN);
        for x in (4 * CHUNK_Q - 2999)..(4 * CHUNK_Q + 30_000) {
            let n = value_noise(r[3], r[4], x, 70_000);
            // A step of the noise's 1/1024 fraction moves it by at most 65,536 · 1.5 / 1024.
            assert!((n - last).abs() <= 128, "{x}: {last} to {n}");
            seen = (seen.0.min(n), seen.1.max(n));
            last = n;
        }
        assert!(seen.0 < -1000 && seen.1 > 1000, "{seen:?}");
        // About half the points are kept, in patches.
        let got = count(&flat(), &rules) as f64 / (4.0 * points());
        assert!((0.2..0.8).contains(&got), "{got}");
    }

    #[test]
    fn nothing_grows_over_holes() {
        let holed = tile(2, 3, |_, _| 0.0, |_, _| [255, 0], |i, j| i < 64 && j < 64);
        let view = GroundCoverTile::new(&holed, &grid()).unwrap();
        let all = rules(vec![ScatterRule::new(0, 100.0, 5)]);
        let mut out = Vec::new();
        for c in chunks() {
            scatter_ground_cover(&view, &all, c, &grid(), &mut out);
            let first = c.x % 2 == 0 && c.z % 2 == 0;
            assert_eq!(
                out.len(),
                if first { 0 } else { points() as usize },
                "{c:?}"
            );
        }
    }

    #[test]
    fn plants_sit_on_the_lod0_surface() {
        let hills = tile(
            2,
            3,
            |i, j| {
                6.0 * ((i as f64) * 0.11).sin()
                    + 3.0 * ((j as f64) * 0.07).cos()
                    + (i * j % 7) as f64 * 0.1
            },
            |_, _| [255, 0],
            |_, _| false,
        );
        let view = GroundCoverTile::new(&hills, &grid()).unwrap();
        let all = rules(vec![ScatterRule::new(0, 100.0, 6)]);
        let mut out = Vec::new();
        for c in chunks() {
            scatter_ground_cover(&view, &all, c, &grid(), &mut out);
            assert_eq!(out.len(), points() as usize);
            let (cx, cz) = ((c.x % 2) as f64 * 64.0, (c.z % 2) as f64 * 64.0);
            for i in out.iter().step_by(37) {
                let o = i.offset_m();
                let want = hills.height_at_local(cx + f64::from(o.x), cz + f64::from(o.z));
                assert!(
                    (f64::from(i.y) / 1024.0 - want).abs() < 2.0 / 1024.0,
                    "{i:?}: {want}"
                );
            }
        }
    }

    #[test]
    fn rules_share_points_without_stacking() {
        let per_m2 = GroundCoverPoints::get().per_m2() as f32;
        let both = rules(vec![
            ScatterRule::new(0, per_m2 * 0.6, 7),
            ScatterRule::new(1, per_m2 * 0.6, 8),
        ]);
        let view = GroundCoverTile::new(&flat(), &grid()).unwrap();
        let mut out = Vec::new();
        let mut by_type = [0usize; 2];
        for c in chunks() {
            scatter_ground_cover(&view, &both, c, &grid(), &mut out);
            let mut xz: Vec<u32> = out.iter().map(|i| i.xz).collect();
            xz.dedup();
            assert_eq!(xz.len(), out.len(), "one plant a point");
            for i in &out {
                by_type[usize::from(i.type_index())] += 1;
            }
        }
        // The first rule takes its 60 %, the second the 40 % left.
        let n = 4.0 * points();
        assert!((by_type[0] as f64 / n - 0.6).abs() < 0.01, "{by_type:?}");
        assert!((by_type[1] as f64 / n - 0.4).abs() < 0.01, "{by_type:?}");
    }

    #[test]
    fn the_density_scale_thins_and_is_clamped() {
        let per_m2 = GroundCoverPoints::get().per_m2() as f32;
        let mut half = rules(vec![ScatterRule::new(0, per_m2 * 0.5, 9)]);
        let full = count(&flat(), &half);
        half.set_density_scale(0.5);
        let thinned = count(&flat(), &half);
        assert!((thinned as f64 / full as f64 - 0.5).abs() < 0.02);
        // Thinning keeps a subset: the same draws against a smaller chance.
        half.set_density_scale(9.0);
        assert_eq!(half.density_scale(), 2.0);
        assert_eq!(count(&flat(), &half), 4 * points() as usize);
        half.set_density_scale(f32::NAN);
        assert_eq!(count(&flat(), &half), full);
    }

    #[test]
    fn a_chunk_scatters_the_same_alone_and_twice() {
        let view = GroundCoverTile::new(&flat(), &grid()).unwrap();
        let all = rules(vec![ScatterRule::new(0, 2.0, 10)]);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        scatter_ground_cover(&view, &all, chunks()[1], &grid(), &mut a);
        scatter_ground_cover(&view, &all, chunks()[0], &grid(), &mut b);
        assert_ne!(a, b, "chunks differ by their hashes");
        scatter_ground_cover(&view, &all, chunks()[1], &grid(), &mut b);
        assert_eq!(a, b);
        // Another world seed grows another set; a chunk outside the cell grows nothing.
        let other = GroundCoverRules::new(8, &[grass(0)], &[ScatterRule::new(0, 2.0, 10)]).unwrap();
        scatter_ground_cover(&view, &other, chunks()[1], &grid(), &mut b);
        assert_ne!(a, b);
        scatter_ground_cover(
            &view,
            &all,
            GroundCoverChunk { x: 6, z: 6 },
            &grid(),
            &mut b,
        );
        assert!(b.is_empty());
        // Chunks and cells line up.
        let g = grid();
        let c = GroundCoverChunk::containing(chunks()[3].min_corner(&g), &g);
        assert_eq!(c, chunks()[3]);
        assert_eq!(c.cell(&g), CellId::new(0, 2, 3, 0).unwrap());
    }

    #[test]
    fn spline_distance_keeps_plants_off_a_road_measured_from_its_edge() {
        let g = grid();
        let ground = flat();
        let min = ground.cell().bounds(&g).min.0;
        // A road 6 m wide along X through the middle of the tile.
        let z = min.z + 64.0;
        let road = GroundCoverSpline {
            kind: SplineKind::Road,
            points: vec![[min.x - 50.0, z], [min.x + 60.0, z], [min.x + 200.0, z]],
            half_widths_m: vec![3.0, 3.0, 3.0],
        };
        let splines = GroundCoverSplines::new(vec![road]).unwrap();
        let view = GroundCoverTile::new(&ground, &g)
            .unwrap()
            .with_splines(&splines, &g);
        // On the centre line, 3 m past the edge, and 61 m past it (in quarter metres); every
        // other kind is far.
        assert_eq!(view.spline(10, 64) & 255, 0);
        assert_eq!(view.spline(10, 70) & 255, 12);
        assert_eq!(view.spline(10, 0) & 255, 244);
        assert_eq!(view.spline(10, 70) >> 8, 0xff_ffff);
        // Without splines every sample is far from everything.
        let bare = GroundCoverTile::new(&ground, &g).unwrap();
        assert_eq!(bare.spline(10, 64), u32::MAX);

        let mut kept = ScatterRule::new(0, 3.0, 1);
        kept.spline_distance = Some((SplineKind::Road, DensityCurve::rising(2.0, 4.0).unwrap()));
        let rules_off = rules(vec![kept.clone()]);
        let mut out = Vec::new();
        let mut far = 0;
        for c in chunks() {
            scatter_ground_cover(&view, &rules_off, c, &g, &mut out);
            let corner = c.min_corner(&g).0;
            for p in &out {
                let edge = (corner.z + f64::from(p.offset_m().z) - z).abs() - 3.0;
                assert!(edge > 1.8, "a plant {edge} m from the road's edge");
                far += usize::from(edge > 4.0);
            }
        }
        assert!(far > 30_000, "{far}");
        // A rule measured from paths grows as if there were no splines; so does the road
        // rule on a tile view without them.
        kept.spline_distance = Some((SplineKind::Path, DensityCurve::rising(2.0, 4.0).unwrap()));
        let plain = rules(vec![ScatterRule::new(0, 3.0, 1)]);
        let path = rules(vec![kept]);
        let mut total = |view: &GroundCoverTile, rules: &GroundCoverRules| {
            chunks()
                .iter()
                .map(|&c| {
                    scatter_ground_cover(view, rules, c, &g, &mut out);
                    out.len()
                })
                .sum::<usize>()
        };
        assert_eq!(total(&view, &path), total(&view, &plain));
        assert_eq!(total(&bare, &rules_off), total(&bare, &plain));
        // Bad splines are refused.
        let bad = |points: Vec<[f64; 2]>, half: Vec<f32>| {
            GroundCoverSplines::new(vec![GroundCoverSpline {
                kind: SplineKind::Road,
                points,
                half_widths_m: half,
            }])
        };
        assert!(bad(vec![], vec![]).is_err());
        assert!(bad(vec![[0.0, 0.0]], vec![]).is_err());
        assert!(bad(vec![[f64::NAN, 0.0]], vec![1.0]).is_err());
        assert!(bad(vec![[0.0, 0.0]], vec![-1.0]).is_err());
        assert!(bad(vec![[0.0, 0.0]], vec![1.0]).is_ok());
    }

    #[test]
    fn rules_that_ground_cover_cannot_read_are_refused() {
        let tree = FoliageType::new(1, "tree", FoliageTier::Persistent, 4.0);
        let types = [grass(0), tree];
        // Persistent rules are the cook's: left out.
        let kept = GroundCoverRules::new(1, &types, &[ScatterRule::new(1, 0.1, 1)]).unwrap();
        assert!(kept.is_empty());
        let mut road = ScatterRule::new(0, 1.0, 2);
        road.spline_distance = Some((SplineKind::Road, DensityCurve::rising(0.0, 64.0).unwrap()));
        assert!(GroundCoverRules::new(1, &types, &[road.clone()]).is_err());
        road.spline_distance = Some((SplineKind::Road, DensityCurve::rising(0.0, 2.0).unwrap()));
        assert!(GroundCoverRules::new(1, &types, &[road]).is_ok());
        let mut layers = ScatterRule::new(0, 1.0, 3);
        layers.layer_weights = (0..5)
            .map(|k| (TerrainLayerId(k), DensityCurve::one()))
            .collect();
        assert!(GroundCoverRules::new(1, &types, &[layers]).is_err());
        let many: Vec<ScatterRule> = (0..17).map(|k| ScatterRule::new(0, 1.0, k)).collect();
        assert!(GroundCoverRules::new(1, &types, &many).is_err());
        assert!(GroundCoverRules::new(1, &types, &[ScatterRule::new(4, 1.0, 1)]).is_err());
        assert!(GroundCoverRules::new(1, &types, &[ScatterRule::new(0, -1.0, 1)]).is_err());
        // A table out of place.
        let moved = [types[1].clone(), types[0].clone()];
        assert!(matches!(
            GroundCoverRules::new(1, &moved, &[]),
            Err(TerrainError::BadFoliageTable(_))
        ));
        // Tiles the scatter cannot read.
        let coarse = GridDesc::new(96.0, 3, 4, 64.0).unwrap();
        assert!(GroundCoverTile::new(&flat(), &coarse).is_err());
    }
}
