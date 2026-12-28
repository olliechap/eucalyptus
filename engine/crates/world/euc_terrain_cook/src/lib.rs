//! `euc_terrain_cook`: the cook side of terrain. It turns float **source tiles** into the
//! quantised cooked tiles `euc_terrain` reads.
//!
//! Built so far: [`SourceTile`], [`SourceSet`] and the tile cook ([`SourceSet::cook`],
//! [`SourceSet::cook_all`]): heights quantised onto each tile's height lattice, normals,
//! packed layer weights, the hole mask and each quad's dominant layer (TERR-01). Roads
//! (TERR-07): a [`RoadCurve`] sampled from a `SplineRoad`, [`SourceSet::apply_roads`], which
//! flattens and paints the source tiles under them, [`find_junctions`], [`extrude_roads`]
//! for the road and junction meshes, and [`cook_road_data`] for each cell's lane records.
//! Far heightfields (TERR-02): [`SourceSet::cook_far`]. Persistent foliage (TERR-08):
//! [`FoliageScatter`] turns foliage types, scatter rules and hand placements into each cell's
//! instance list, and [`forest::forest_dense`] is the dense-forest test world. Editing
//! (TERR-12): a [`TerrainDocument`] takes [`TerrainEdit`]s (strokes, splines, foliage) with
//! undo and redo, serialises its history ([`encode_edits`]; magic `MTED`) and cooks again
//! only the region an edit made stale; with the `tools` feature the `terrain_*` agent surface
//! ([`TerrainSurface`]) drives it in a headless session. Source tiles on disk (TERR-20):
//! [`read_source_dir`], [`write_source_dir`] and the document's `open` and `save`. The cook
//! through the derived-data cache (TERR-23): [`TerrainCooker`] cooks each cell's tile, far
//! tile and foliage list as a cached step keyed by what it reads, from a [`TerrainSources`]
//! (a [`SourceSet`] in memory or a [`SourceDir`] on disk). The shelter mask (TERR-39):
//! [`TerrainCooker::with_shelter`] also cooks each cell's `"shelter"` payload, the sky exposure
//! and puddle capacity `euc_weather` reads, and a data layer's where it differs; `eucalyptus-cook terrain shelter` (TERR-43, the `command`
//! feature) does so for a world file and lists them in its manifest. Writes from generators (PROC-21):
//! [`TerrainSourceWriter`] writes heights and layer weights into whole cells and replaces only
//! the parts its [`SourceWriteRecord`] says it wrote and that nobody has changed since.
//!
//! # Shared edges
//!
//! Neighbouring tiles repeat the samples on their shared edge, and each tile has its own
//! height step (`2^e` metres, the finest that holds its range). The cook makes both tiles
//! decode a shared sample to the same bits (module invariant 3):
//!
//! 1. A shared sample has one **owner**: of the tiles that hold it, the one with the greatest
//!    `(y, x)` cell coordinates. Every tile takes the owner's source height, so sources that
//!    disagree on an edge still cook without a crack.
//! 2. The height is rounded to the coarsest step among the tiles that hold the sample. Steps
//!    are powers of two and offsets are whole steps, so every finer tile stores that height
//!    exactly.
//! 3. Where a hero tile (513²) meets a standard tile (129²), the hero tile's edge samples
//!    between the shared 1 m samples are put on the straight line between them, which is the
//!    edge the standard tile draws.
//!
//! A tile's cook reads only the sources of the cells within two cells of it, so
//! [`SourceSet::cook`] of one cell and [`SourceSet::cook_all`] give the same bytes, on any
//! machine and in any order. Only `f64` add, multiply, divide, round and square root are used.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod cache;
mod debug;
mod edit;
mod edit_log;
mod erosion;
mod far;
mod foliage;
pub mod forest;
mod heightmap;
mod junctions;
mod placed;
mod preview;
mod road_mesh;
mod roads;
mod shelter;
mod source_files;
mod source_writer;
mod spline_writer;
#[cfg(feature = "command")]
mod terrain_command;

use std::collections::BTreeMap;

use euc_math::{OctNormal16, Vec3};
use euc_terrain::{
    HeightfieldTile, TerrainError, TerrainLayerId, TileParts, HERO_TILE_RESOLUTION,
    MAX_HEIGHT_SCALE_LOG2, MAX_TILE_LAYERS, MIN_HEIGHT_SCALE_LOG2, TILE_RESOLUTION,
};
use euc_world::{CellId, GridDesc};

#[cfg(feature = "tools")]
pub use agent_surface::{
    install_document, CaptureRequest, CaptureView, DebugViewCapture, SessionTerrain,
    TerrainSurface, TERRAIN_INVARIANTS,
};
pub use cache::{
    source_tile_hash, SourceDir, TerrainCook, TerrainCooker, TerrainSources, TerrainStep,
    TERRAIN_FAR_SOURCE_STEP, TERRAIN_FAR_STEP, TERRAIN_FOLIAGE_STEP, TERRAIN_STEP_VERSION,
    TERRAIN_TILE_STEP,
};
pub use debug::draw_splines;
pub use edit::{
    BrushOp, BrushStroke, EditId, EditReceipt, FoliageInputs, RecookReport, StrokeSample,
    TerrainDocument, TerrainEdit, MAX_BRUSH_RADIUS_M, MAX_EDIT_PLACEMENTS, MAX_RAISE_PER_DAB_M,
    MAX_STROKE_SAMPLES, MAX_UNDO,
};
pub use edit_log::{decode_edits, encode_edits, EDIT_LOG_MAGIC, EDIT_LOG_VERSION};
use erosion::erode_sources;
pub use erosion::{
    ErodeRegion, Erosion, MAX_EROSION_ITERATIONS, MAX_EROSION_SAMPLES, MAX_RAIN_M_PER_S,
    MAX_TALUS_SLOPE,
};
pub use foliage::{FoliageScatter, ScatterExclusion, MAX_SCATTER_LATTICE_CELLS, SCATTER_ROUNDS};
pub use heightmap::{heightmap_samples, MAX_HEIGHTMAP_SIDE};
pub use junctions::{
    find_junctions, open_spans, Junction, JunctionArm, JunctionParams, JunctionSpan,
};
pub use placed::TerrainPlaced;
pub use preview::{
    draw_rule_preview, PreviewChange, PreviewInstance, RuleChange, RulePreview, MAX_PREVIEW_CELLS,
};
pub use road_mesh::{cook_road_data, extrude_roads, RoadMeshChunk, RoadMeshParams};
pub use roads::{ground_cover_splines, RoadCurve, Station, STATION_SPACING_M};
pub use shelter::{
    ShelterCanopy, ShelterConflict, ShelterInputs, ShelterLayer, ShelterMesh, ShelterState,
    HOLLOW_M, ROAD_SHED_SLOPE, SHED_SLOPE, SHELTER_CLEARANCE_M, TERRAIN_SHELTER_STEP,
};
pub use source_files::{
    decode_source_tile, encode_source_tile, read_source_dir, source_cell_dir, write_source_dir,
    write_source_dir_in_content, SaveReport, SourceMeta, SourceTileFiles, HEIGHT_FILE, HOLES_FILE,
    MAX_SOURCE_FILE_LAYERS, META_FILE, SOURCE_FILE_VERSION, SOURCE_ZSTD_LEVEL, WEIGHTS_FILE,
};
pub use source_writer::{
    KeptBecause, KeptPart, SourcePart, SourceSamples, SourceWrite, SourceWriteRecord,
    SourceWriteReport, TerrainSourceWriter, WrittenCell, SOURCE_WRITE_RECORD_VERSION,
};
pub use spline_writer::{
    spline_hash, KeptSpline, KeptSplineBecause, SplineWrite, SplineWriteReport,
    TerrainSplineWriter, WrittenSpline,
};
#[cfg(feature = "command")]
pub use terrain_command::{cook_terrain_shelter, shelter_asset_id, TerrainShelterReport};

/// Greatest source height, up or down, the cook accepts: the grid's vertical half extent.
pub const MAX_SOURCE_HEIGHT_M: f32 = GridDesc::VERTICAL_HALF_EXTENT_M as f32;

/// One layer's weights over a source tile.
#[derive(Clone, PartialEq, Debug)]
pub struct SourceLayer {
    pub id: TerrainLayerId,
    /// `n * n` weights, row-major (Z rows), 255 = fully this layer.
    pub weights: Vec<u8>,
}

/// The authored form of one cell's terrain: float heights, so edits never re-quantise
/// (module invariant 4). `n` is `resolution`, `q` is `n - 1`.
#[derive(Clone, PartialEq, Debug)]
pub struct SourceTile {
    /// A level-0, slab-0 cell.
    pub cell: CellId,
    /// 129, or 513 for a hero-detail tile.
    pub resolution: u16,
    /// `n * n` world heights in metres, row-major (Z rows).
    pub heights: Vec<f32>,
    /// Any number of layers; at most 8 may have a non-zero weight anywhere in the tile.
    pub layers: Vec<SourceLayer>,
    /// `q * q` flags, true where the quad is cut out, or empty for no holes.
    pub holes: Vec<bool>,
}

impl SourceTile {
    /// A tile with no layers or holes whose height at sample `(i, j)` is `height(i, j)`.
    pub fn from_fn(
        cell: CellId,
        resolution: u16,
        mut height: impl FnMut(usize, usize) -> f32,
    ) -> SourceTile {
        let n = usize::from(resolution);
        let mut heights = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                heights.push(height(i, j));
            }
        }
        SourceTile {
            cell,
            resolution,
            heights,
            layers: Vec::new(),
            holes: Vec::new(),
        }
    }
}

#[derive(thiserror::Error, Clone, PartialEq, Debug)]
pub enum TerrainCookError {
    #[error("bad grid: {0}")]
    BadGrid(String),
    /// A heightmap import was refused (APIPE-11).
    #[error("heightmap: {0}")]
    Heightmap(String),
    #[error("bad source tile for cell {cell}: {reason}")]
    BadSource { cell: CellId, reason: &'static str },
    #[error("two source tiles for cell {0}")]
    DuplicateSource(CellId),
    #[error("no source tile for cell {0}")]
    NoSource(CellId),
    #[error("too many layers in tile {cell}: {count} > 8")]
    TooManyLayers { cell: CellId, count: usize },
    /// The tile's heights span more than the coarsest height step can hold (about 65 km).
    #[error("heights of cell {cell} span {range_m} m, more than a tile can hold")]
    HeightRange { cell: CellId, range_m: f64 },
    /// A spline the cook cannot use.
    #[error(transparent)]
    Spline(TerrainError),
    /// A foliage type, scatter rule or placement the cook cannot use, or a rule too fine to
    /// scatter (TERR-08).
    #[error(transparent)]
    Foliage(TerrainError),
    /// A mesh, canopy or data layer state the shelter cook cannot use (TERR-39).
    #[error("shelter: {0}")]
    Shelter(String),
    /// An editor command the document cannot apply (TERR-12).
    #[error("bad edit: {0}")]
    BadEdit(&'static str),
    /// Bytes that are not an edit log this build reads (TERR-12).
    #[error("edit log does not decode: {0}")]
    EditLogDecode(&'static str),
    /// A source tile file (TERR-20) that cannot be read or written, or does not decode.
    #[error("source tile file {path}: {reason}")]
    SourceFile { path: String, reason: String },
    /// A cell's files do not match the BLAKE3 hashes its `meta.ron` holds (TERR-31): most
    /// likely a save that stopped part way, since a save renames the meta last. `files` are the
    /// mismatched files in write order (`holes.bits` too when it is present but the meta names
    /// none, or missing but named); `path` is the meta's. Nothing of the cell is decoded, so a
    /// tool can offer to restore the cell from version control or the last good save.
    #[error("source tiles of cell {cell} are torn: {} do not match {path}", files.join(", "))]
    TornSource {
        cell: CellId,
        path: String,
        files: Vec<&'static str>,
    },
    /// A cached cook step (TERR-23) that failed, was not deterministic or could not reach the
    /// cache; the reason names the step.
    #[error("cell {cell}: {reason}")]
    Step { cell: CellId, reason: String },
    #[error("cooked tile for cell {cell} is not valid: {source}")]
    Tile { cell: CellId, source: TerrainError },
}

/// The source tiles of a world, or of a region of one, checked and ready to cook.
#[derive(Clone, Debug)]
pub struct SourceSet {
    grid: GridDesc,
    tiles: BTreeMap<CellId, SourceTile>,
}

/// Fine lattice units across one cell: a hero tile's quads. A standard tile's sample is every
/// fourth unit.
const FINE: i64 = 512;

impl SourceSet {
    /// Checks every tile: a level-0, slab-0 cell of the grid, once; 129 or 513 samples a side;
    /// finite heights within [`MAX_SOURCE_HEIGHT_M`]; layers and holes of the right size.
    pub fn new(grid: GridDesc, tiles: Vec<SourceTile>) -> Result<SourceSet, TerrainCookError> {
        grid.validate()
            .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
        let mut map = BTreeMap::new();
        for tile in tiles {
            let cell = tile.cell;
            check_source(&grid, &tile)
                .map_err(|reason| TerrainCookError::BadSource { cell, reason })?;
            if map.insert(cell, tile).is_some() {
                return Err(TerrainCookError::DuplicateSource(cell));
            }
        }
        Ok(SourceSet { grid, tiles: map })
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// The cells with a source tile, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.tiles.keys().copied()
    }

    pub fn tile(&self, cell: CellId) -> Option<&SourceTile> {
        self.tiles.get(&cell)
    }

    /// Cooks one cell's tile. The result depends only on the sources within two cells of it.
    pub fn cook(&self, cell: CellId) -> Result<HeightfieldTile, TerrainCookError> {
        let tile = self
            .tiles
            .get(&cell)
            .ok_or(TerrainCookError::NoSource(cell))?;
        let mut scales = BTreeMap::new();
        let (cx, cy) = (i64::from(cell.x()), i64::from(cell.y()));
        for y in cy - 1..=cy + 1 {
            for x in cx - 1..=cx + 1 {
                if let Some(near) = self.tile_at(x, y) {
                    scales.insert(near.cell, self.scale_log2(near)?);
                }
            }
        }
        self.cook_tile(tile, &scales)
    }

    /// Cooks every tile, in ascending cell order. Each is what [`SourceSet::cook`] returns.
    pub fn cook_all(&self) -> Result<Vec<HeightfieldTile>, TerrainCookError> {
        let mut scales = BTreeMap::new();
        for tile in self.tiles.values() {
            scales.insert(tile.cell, self.scale_log2(tile)?);
        }
        self.tiles
            .values()
            .map(|tile| self.cook_tile(tile, &scales))
            .collect()
    }

    fn tile_at(&self, cx: i64, cy: i64) -> Option<&SourceTile> {
        let side = i64::from(self.grid.cells_per_side(0));
        if cx < 0 || cy < 0 || cx >= side || cy >= side {
            return None;
        }
        self.tiles.get(&CellId::new(0, cx as u32, cy as u32, 0)?)
    }

    /// The tiles that hold the fine-lattice point `(px, py)` as a sample, owner first, and
    /// whether a standard tile touches the point without holding it (the point is between
    /// two of its edge samples).
    fn point(&self, px: i64, py: i64) -> Point<'_> {
        let mut point = Point {
            holders: [None; 4],
            count: 0,
            between_coarse_samples: false,
        };
        let (cx, cy) = (px.div_euclid(FINE), py.div_euclid(FINE));
        let on_x_edge = px.rem_euclid(FINE) == 0;
        let on_y_edge = py.rem_euclid(FINE) == 0;
        // Descending (y, x): the first holder found is the owner.
        for y in [Some(cy), on_y_edge.then_some(cy - 1)]
            .into_iter()
            .flatten()
        {
            for x in [Some(cx), on_x_edge.then_some(cx - 1)]
                .into_iter()
                .flatten()
            {
                let Some(tile) = self.tile_at(x, y) else {
                    continue;
                };
                let step = FINE / (i64::from(tile.resolution) - 1);
                let (lx, ly) = (px - x * FINE, py - y * FINE);
                if lx % step == 0 && ly % step == 0 {
                    point.holders[point.count] =
                        Some((tile, (lx / step) as usize, (ly / step) as usize));
                    point.count += 1;
                } else {
                    point.between_coarse_samples = true;
                }
            }
        }
        point
    }

    /// The source height of sample `(i, j)` of `tile` after edge ownership: the owner's value
    /// for a shared sample, the tile's own otherwise.
    fn owned_height(&self, tile: &SourceTile, i: usize, j: usize) -> f32 {
        let n = usize::from(tile.resolution);
        let last = n - 1;
        if i > 0 && i < last && j > 0 && j < last {
            return tile.heights[j * n + i];
        }
        let (px, py) = fine_coords(tile, i, j);
        match self.point(px, py).holders[0] {
            Some((owner, oi, oj)) => owner.heights[oj * usize::from(owner.resolution) + oi],
            None => tile.heights[j * n + i],
        }
    }

    /// The tile's height step: the finest that holds its range with room for edge snapping.
    fn scale_log2(&self, tile: &SourceTile) -> Result<i8, TerrainCookError> {
        let n = usize::from(tile.resolution);
        let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
        for j in 0..n {
            for i in 0..n {
                let h = self.owned_height(tile, i, j);
                min = min.min(h);
                max = max.max(h);
            }
        }
        let range_m = f64::from(max) - f64::from(min);
        (MIN_HEIGHT_SCALE_LOG2..=MAX_HEIGHT_SCALE_LOG2)
            .find(|e| range_m / step_m(*e) <= usable_steps(*e))
            .ok_or(TerrainCookError::HeightRange {
                cell: tile.cell,
                range_m,
            })
    }

    /// The cooked world height at a fine-lattice point: the same value for every tile that
    /// holds the point. `None` where no tile holds it.
    fn final_height(&self, px: i64, py: i64, scales: &BTreeMap<CellId, i8>) -> Option<f64> {
        let point = self.point(px, py);
        let (owner, oi, oj) = point.holders[0]?;
        let coarsest = point
            .holders
            .iter()
            .flatten()
            .filter_map(|(tile, _, _)| scales.get(&tile.cell).copied())
            .max()?;
        let step = step_m(coarsest);
        let height = if point.between_coarse_samples {
            // A hero tile's edge sample between two samples of a standard neighbour: on the
            // straight line the neighbour draws between them.
            let (kx, ky) = (px.rem_euclid(4), py.rem_euclid(4));
            let (a, b, k) = if kx != 0 {
                ((px - kx, py), (px - kx + 4, py), kx)
            } else {
                ((px, py - ky), (px, py - ky + 4), ky)
            };
            let a = self.final_height(a.0, a.1, scales)?;
            let b = self.final_height(b.0, b.1, scales)?;
            a + (b - a) * (k as f64 / 4.0)
        } else {
            f64::from(owner.heights[oj * usize::from(owner.resolution) + oi])
        };
        Some((height / step).round() * step)
    }

    fn cook_tile(
        &self,
        tile: &SourceTile,
        scales: &BTreeMap<CellId, i8>,
    ) -> Result<HeightfieldTile, TerrainCookError> {
        let cell = tile.cell;
        let n = usize::from(tile.resolution);
        let last = n - 1;
        let scale_log2 = scales
            .get(&cell)
            .copied()
            .ok_or(TerrainCookError::NoSource(cell))?;
        let step = step_m(scale_log2);

        // Final heights, in whole steps of this tile.
        let mut steps = vec![0i64; n * n];
        for j in 0..n {
            for i in 0..n {
                let height = if i > 0 && i < last && j > 0 && j < last {
                    (f64::from(tile.heights[j * n + i]) / step).round() * step
                } else {
                    let (px, py) = fine_coords(tile, i, j);
                    self.final_height(px, py, scales)
                        .ok_or(TerrainCookError::NoSource(cell))?
                };
                steps[j * n + i] = (height / step) as i64;
            }
        }
        let offset = steps.iter().copied().min().unwrap_or(0);
        let top = steps.iter().copied().max().unwrap_or(0);
        if top - offset > i64::from(u16::MAX) || i32::try_from(offset).is_err() {
            return Err(TerrainCookError::HeightRange {
                cell,
                range_m: (top - offset) as f64 * step,
            });
        }
        let heights: Vec<u16> = steps.iter().map(|s| (s - offset) as u16).collect();

        // Normals from central differences of the final heights, reaching into the
        // neighbouring tiles so shading has no seam. Where no neighbour has a sample one step
        // out, the difference is one-sided.
        let spacing_m = self.grid.leaf_size_m / last as f64;
        let fine_step = FINE / last as i64;
        let (px0, py0) = fine_coords(tile, 0, 0);
        let height_at = |i: i64, j: i64| -> Option<f64> {
            if i >= 0 && j >= 0 && i < n as i64 && j < n as i64 {
                Some(steps[j as usize * n + i as usize] as f64 * step)
            } else {
                self.final_height(px0 + i * fine_step, py0 + j * fine_step, scales)
            }
        };
        let slope = |here: f64, before: Option<f64>, after: Option<f64>| -> f64 {
            let span = f64::from(u8::from(before.is_some()) + u8::from(after.is_some()));
            (after.unwrap_or(here) - before.unwrap_or(here)) / (span.max(1.0) * spacing_m)
        };
        let mut normals = Vec::with_capacity(n * n);
        for j in 0..n as i64 {
            for i in 0..n as i64 {
                let here = steps[j as usize * n + i as usize] as f64 * step;
                let sx = slope(here, height_at(i - 1, j), height_at(i + 1, j));
                let sz = slope(here, height_at(i, j - 1), height_at(i, j + 1));
                let inv_len = 1.0 / (sx * sx + 1.0 + sz * sz).sqrt();
                normals.push(OctNormal16::encode(Vec3::new(
                    (-sx * inv_len) as f32,
                    inv_len as f32,
                    (-sz * inv_len) as f32,
                )));
            }
        }

        // Layers: those with any weight, heaviest first, ties by id.
        let mut used: Vec<(u64, &SourceLayer)> = tile
            .layers
            .iter()
            .map(|layer| (layer.weights.iter().map(|w| u64::from(*w)).sum(), layer))
            .filter(|(total, _)| *total > 0)
            .collect();
        if used.len() > MAX_TILE_LAYERS {
            return Err(TerrainCookError::TooManyLayers {
                cell,
                count: used.len(),
            });
        }
        used.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
        let mut weights = vec![[0u8; 4]; 2 * n * n];
        for (slot, (_, layer)) in used.iter().enumerate() {
            let plane = &mut weights[(slot / 4) * n * n..][..n * n];
            for (texel, weight) in plane.iter_mut().zip(&layer.weights) {
                texel[slot % 4] = *weight;
            }
        }

        // Each quad's dominant layer: the greatest summed weight of its four corners, the
        // heavier layer of the tile on a tie.
        let mut quad_material = vec![0u8; last * last];
        if !used.is_empty() {
            for qz in 0..last {
                for qx in 0..last {
                    let mut best = (0u32, 0u8);
                    for (slot, (_, layer)) in used.iter().enumerate() {
                        let w = |i: usize, j: usize| u32::from(layer.weights[j * n + i]);
                        let sum = w(qx, qz) + w(qx + 1, qz) + w(qx, qz + 1) + w(qx + 1, qz + 1);
                        if sum > best.0 {
                            best = (sum, slot as u8);
                        }
                    }
                    quad_material[qz * last + qx] = best.1;
                }
            }
        }

        let mut holes = vec![0u8; last * last / 8];
        for (quad, _) in tile.holes.iter().enumerate().filter(|(_, hole)| **hole) {
            holes[quad / 8] |= 1 << (quad % 8);
        }

        HeightfieldTile::new(TileParts {
            cell,
            resolution: tile.resolution,
            spacing_m: spacing_m as f32,
            height_scale_log2: scale_log2,
            height_offset_steps: offset as i32,
            heights,
            normals,
            weights,
            layer_ids: used.iter().map(|(_, layer)| layer.id).collect(),
            holes,
            quad_material,
        })
        .map_err(|source| TerrainCookError::Tile { cell, source })
    }
}

struct Point<'a> {
    /// The tiles that hold the point as a sample, with the sample's indices; owner first.
    holders: [Option<(&'a SourceTile, usize, usize)>; 4],
    count: usize,
    between_coarse_samples: bool,
}

/// Sample `(i, j)` of `tile` on the world's fine lattice.
fn fine_coords(tile: &SourceTile, i: usize, j: usize) -> (i64, i64) {
    let step = FINE / (i64::from(tile.resolution) - 1);
    (
        i64::from(tile.cell.x()) * FINE + i as i64 * step,
        i64::from(tile.cell.y()) * FINE + j as i64 * step,
    )
}

fn step_m(scale_log2: i8) -> f64 {
    // 2^n built from its exponent bits: exact for every i8, with no platform `powi`.
    f64::from_bits(((i64::from(scale_log2) + 1023) as u64) << 52)
}

/// Steps of range a tile with this scale may use. A shared sample is rounded to a step as
/// coarse as [`MAX_HEIGHT_SCALE_LOG2`], which can move it half that step either way, and
/// rounding to the tile's own step moves the ends half a step each; the rest of the 65,535
/// steps is the tile's.
fn usable_steps(scale_log2: i8) -> f64 {
    let snap = 1u32 << (MAX_HEIGHT_SCALE_LOG2 - scale_log2);
    f64::from(u32::from(u16::MAX) - snap - 2)
}

fn check_source(grid: &GridDesc, tile: &SourceTile) -> Result<(), &'static str> {
    if tile.cell.level() != 0 || tile.cell.slab() != 0 {
        return Err("cell is not a level-0, slab-0 cell");
    }
    if !grid.contains_cell(tile.cell) {
        return Err("cell is outside the grid");
    }
    if tile.resolution != TILE_RESOLUTION && tile.resolution != HERO_TILE_RESOLUTION {
        return Err("resolution is not 129 or 513");
    }
    let n = usize::from(tile.resolution);
    if tile.heights.len() != n * n {
        return Err("wrong number of heights");
    }
    if tile
        .heights
        .iter()
        .any(|h| h.is_nan() || h.abs() > MAX_SOURCE_HEIGHT_M)
    {
        return Err("a height is not a number or is out of range");
    }
    for (at, layer) in tile.layers.iter().enumerate() {
        if layer.id == TerrainLayerId::NONE {
            return Err("a layer has the unused marker as its id");
        }
        if layer.weights.len() != n * n {
            return Err("a layer has the wrong number of weights");
        }
        if tile.layers[..at].iter().any(|other| other.id == layer.id) {
            return Err("a layer is listed twice");
        }
    }
    if !tile.holes.is_empty() && tile.holes.len() != (n - 1) * (n - 1) {
        return Err("wrong number of hole flags");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    fn cook_one(tile: SourceTile) -> Result<HeightfieldTile, TerrainCookError> {
        let cell = tile.cell;
        SourceSet::new(grid(), vec![tile])?.cook(cell)
    }

    #[test]
    fn a_flat_tile_cooks_to_one_height() {
        let tile = cook_one(SourceTile::from_fn(cell(3, 4), 129, |_, _| 12.5)).unwrap();
        assert_eq!(tile.cell(), cell(3, 4));
        assert_eq!(tile.resolution(), 129);
        assert_eq!(tile.spacing_m(), 1.0);
        assert_eq!(tile.height_scale_log2(), MIN_HEIGHT_SCALE_LOG2);
        assert_eq!(tile.height_offset_m(), 12.5);
        assert!(tile.heights().iter().all(|q| *q == 0));
        assert!(tile
            .normals()
            .iter()
            .all(|n| *n == OctNormal16::encode(Vec3::Y)));
        assert!(tile.layer_ids().is_empty());
        assert!(tile.holes().iter().all(|b| *b == 0));
    }

    #[test]
    fn heights_round_to_the_nearest_step() {
        let source = SourceTile::from_fn(cell(0, 0), 129, |i, j| {
            (i as f32 * 0.37).sin() * 9.0 + j as f32 * 0.123_456
        });
        let tile = cook_one(source.clone()).unwrap();
        let half_step = tile.height_scale_m() / 2.0;
        for j in 0..129u16 {
            for i in 0..129u16 {
                let want = f64::from(source.heights[usize::from(j) * 129 + usize::from(i)]);
                let got = tile.height(i, j).unwrap();
                assert!(
                    (got - want).abs() <= half_step,
                    "({i}, {j}): {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn the_scale_is_the_finest_that_holds_the_range() {
        // A ramp from 0 to `range` metres.
        let scale_for = |range: f32| {
            cook_one(SourceTile::from_fn(cell(0, 0), 129, |i, _| {
                range * i as f32 / 128.0
            }))
            .map(|tile| tile.height_scale_log2())
        };
        assert_eq!(scale_for(0.0), Ok(-10));
        assert_eq!(scale_for(60.0), Ok(-10));
        // 2^-10 m steps hold 62.9 m after the snapping room; 2^-9 hold 126.9 m.
        assert_eq!(scale_for(63.5), Ok(-9));
        assert_eq!(scale_for(100.0), Ok(-9));
        assert_eq!(scale_for(127.5), Ok(-8));
        assert_eq!(scale_for(4000.0), Ok(-4));
        assert_eq!(scale_for(65_000.0), Ok(0));
        assert!(matches!(
            scale_for(66_000.0),
            Err(TerrainCookError::HeightRange { .. })
        ));
        // The offset follows the tile, far from zero.
        let high = cook_one(SourceTile::from_fn(cell(0, 0), 129, |i, _| {
            -90_000.0 + i as f32
        }))
        .unwrap();
        assert_eq!(high.height(0, 0), Some(-90_000.0));
        assert_eq!(high.height(128, 5), Some(-89_872.0));
    }

    #[test]
    fn normals_follow_the_slope() {
        // Rises 1 m per metre along X and falls 0.5 m per metre along Z.
        let tile = cook_one(SourceTile::from_fn(cell(0, 0), 129, |i, j| {
            i as f32 - 0.5 * j as f32
        }))
        .unwrap();
        let want = Vec3::new(-1.0, 1.0, 0.5);
        let len = want.length();
        // Interior, edge (one-sided) and corner samples all see the same plane.
        for index in [64 * 129 + 64, 64, 0, 129 * 129 - 1] {
            let got = tile.normals()[index].decode();
            for (g, w) in [(got.x, want.x), (got.y, want.y), (got.z, want.z)] {
                assert!((g - w / len).abs() < 0.02, "sample {index}: {got:?}");
            }
        }
    }

    fn layer(id: u16, weight: impl Fn(usize, usize) -> u8) -> SourceLayer {
        let mut weights = Vec::with_capacity(129 * 129);
        for j in 0..129 {
            for i in 0..129 {
                weights.push(weight(i, j));
            }
        }
        SourceLayer {
            id: TerrainLayerId(id),
            weights,
        }
    }

    #[test]
    fn layers_pack_heaviest_first_and_quads_take_the_dominant_layer() {
        let mut source = SourceTile::from_fn(cell(0, 0), 129, |_, _| 0.0);
        source.layers = vec![
            // Left quarter of the tile.
            layer(9, |i, _| if i < 32 { 255 } else { 0 }),
            // Never used: dropped.
            layer(4, |_, _| 0),
            // The rest.
            layer(2, |i, _| if i < 32 { 0 } else { 255 }),
            // A light dusting everywhere.
            layer(7, |_, _| 10),
        ];
        let tile = cook_one(source).unwrap();
        assert_eq!(
            tile.layer_ids(),
            &[TerrainLayerId(2), TerrainLayerId(9), TerrainLayerId(7)]
        );
        assert_eq!(tile.weights(0)[0], [0, 255, 10, 0]);
        assert_eq!(tile.weights(0)[100], [255, 0, 10, 0]);
        assert!(tile.weights(1).iter().all(|w| *w == [0; 4]));
        assert_eq!(tile.quad_layer(0, 0), Some(TerrainLayerId(9)));
        assert_eq!(tile.quad_layer(30, 77), Some(TerrainLayerId(9)));
        // Quad 31 has two corners in each layer: the tile's heavier layer wins the tie.
        assert_eq!(tile.quad_layer(31, 0), Some(TerrainLayerId(2)));
        assert_eq!(tile.quad_layer(32, 0), Some(TerrainLayerId(2)));
    }

    #[test]
    fn nine_used_layers_is_an_error_and_eight_fill_both_planes() {
        let mut source = SourceTile::from_fn(cell(1, 1), 129, |_, _| 0.0);
        source.layers = (0..8u16)
            .map(|id| layer(id, move |_, _| 20 + id as u8))
            .collect();
        let tile = cook_one(source.clone()).unwrap();
        assert_eq!(tile.layer_ids().len(), 8);
        assert_eq!(tile.layer_ids()[0], TerrainLayerId(7));
        assert_eq!(tile.weights(1)[5], [23, 22, 21, 20]);
        // A ninth layer with no weight is fine; with weight it is an error.
        source.layers.push(layer(50, |_, _| 0));
        assert!(cook_one(source.clone()).is_ok());
        source.layers[8] = layer(50, |i, j| u8::from(i == 3 && j == 3));
        assert_eq!(
            cook_one(source),
            Err(TerrainCookError::TooManyLayers {
                cell: cell(1, 1),
                count: 9
            })
        );
    }

    #[test]
    fn holes_pack_one_bit_per_quad() {
        let mut source = SourceTile::from_fn(cell(0, 0), 129, |_, _| 0.0);
        source.holes = vec![false; 128 * 128];
        source.holes[5 * 128 + 9] = true;
        source.holes[128 * 128 - 1] = true;
        let tile = cook_one(source).unwrap();
        assert!(tile.is_hole(9, 5));
        assert!(tile.is_hole(127, 127));
        assert_eq!(tile.holes().iter().map(|b| b.count_ones()).sum::<u32>(), 2);
    }

    #[test]
    fn new_refuses_bad_sources() {
        let good = || SourceTile::from_fn(cell(2, 2), 129, |_, _| 1.0);
        let refuse = |change: &dyn Fn(&mut SourceTile)| {
            let mut tile = good();
            change(&mut tile);
            matches!(
                SourceSet::new(grid(), vec![tile]),
                Err(TerrainCookError::BadSource { .. })
            )
        };
        assert!(refuse(&|t| t.cell = CellId::new(1, 0, 0, 0).unwrap()));
        assert!(refuse(&|t| t.cell = CellId::new(0, 0, 0, 1).unwrap()));
        assert!(refuse(&|t| t.cell = cell(16, 0)));
        assert!(refuse(&|t| t.resolution = 257));
        assert!(refuse(&|t| t.heights.push(0.0)));
        assert!(refuse(&|t| t.heights[7] = f32::NAN));
        assert!(refuse(&|t| t.heights[7] = f32::INFINITY));
        assert!(refuse(&|t| t.heights[7] = 2.0e6));
        assert!(refuse(&|t| t.layers.push(layer(u16::MAX, |_, _| 1))));
        assert!(refuse(&|t| t.layers.push(SourceLayer {
            id: TerrainLayerId(1),
            weights: vec![1; 5],
        })));
        assert!(refuse(&|t| {
            t.layers.push(layer(1, |_, _| 1));
            t.layers.push(layer(1, |_, _| 2));
        }));
        assert!(refuse(&|t| t.holes = vec![true; 3]));
        assert_eq!(
            SourceSet::new(grid(), vec![good(), good()]).err(),
            Some(TerrainCookError::DuplicateSource(cell(2, 2)))
        );
        let mut bad_grid = grid();
        bad_grid.leaf_size_m = -1.0;
        assert!(matches!(
            SourceSet::new(bad_grid, vec![]),
            Err(TerrainCookError::BadGrid(_))
        ));
        let set = SourceSet::new(grid(), vec![good()]).unwrap();
        assert_eq!(
            set.cook(cell(0, 0)),
            Err(TerrainCookError::NoSource(cell(0, 0)))
        );
        assert_eq!(set.cells().collect::<Vec<_>>(), vec![cell(2, 2)]);
    }
}
