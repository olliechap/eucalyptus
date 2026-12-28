//! The terrain cook through the derived-data cache (TERR-23): each cell's `"terrain"`,
//! `"terrain_hlod"`, `"foliage"` and `"shelter"` payload is an [`euc_ddc::CookStep`] keyed by exactly what it
//! reads, so a cook after an edit cooks only the payloads whose inputs changed and reads the rest
//! from the cache, local or shared, without reading a source tile.
//!
//! Five steps, all [`Determinism::Strict`](euc_ddc::Determinism) (the cook uses only `f64` add,
//! multiply, divide, round and square root, integer hashing and `euc_math::det`):
//!
//! | Step | One per | Inputs |
//! |---|---|---|
//! | [`TERRAIN_TILE_STEP`] | leaf cell with a source | `cell`; `sources`: the hash of every source within two cells; `roads`: the splines whose conform reaches one of those cells |
//! | [`TERRAIN_FAR_SOURCE_STEP`] | cell of a far level with a source under it | `cell`; `sources`: the hashes of the leaf sources under it and the ring around them |
//! | [`TERRAIN_FAR_STEP`] | the same | `cell`; `far_sources`: the far sources within two far cells, by bytes |
//! | [`TERRAIN_FOLIAGE_STEP`] | leaf cell with a source, in a world with foliage | `cell`; `rules`; `spacing`; `placements`, `exclusions` and `roads` within the scatter's reach; `ground`: the cooked tiles within the reach, by bytes |
//! | [`TERRAIN_SHELTER_STEP`] | leaf cell with a source, in a cook with [`TerrainCooker::with_shelter`]; and one per data layer that changes what is over it | `cell`; `ground`: the cooked tiles within two metres, by bytes; `roads`: the paved splines over it; `roofs`: the triangles over it; `crowns`: the tree crowns over it |
//!
//! Source tiles go into a key by their content hash ([`source_tile_hash`]), not their bytes, as
//! WPART-19's meshes do: the step fetches each tile from [`TerrainSources`] and refuses one
//! whose hash is not the one keyed. The hash is of the decoded tile, so an editor's unsaved
//! tiles and the files a cook farm reads give the same keys. Cooked tiles and far sources go
//! into the steps above them by bytes, so an edit that leaves one as it was stops there.
//! Splines, placements and exclusions go in as `MTED` edit logs, which the steps decode.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_ddc::{CookCtx, CookStep, StepInputs, StepOutput, StepRunner};
use euc_math::{DAabb, DVec3, WorldPos};
use euc_terrain::{
    CollisionClass, DensityCurve, FoliageCellData, FoliageTier, FoliageType, HeightfieldTile,
    ScatterRule, ShadowMode, SplineKind, SplineRoad, Terrain, TerrainLayerId,
};
use euc_weather::{active_shelter, ShelterMask};
use euc_world::{CellId, DataLayerId, GridDesc};

use crate::far::{far_grid, far_source, far_source_leaves, far_tile};
use crate::shelter::{
    is_paved, profile_reach_m, texels_apart, ShelterConflict, ShelterInputs, ShelterPlan,
    ShelterStep, GROUND_REACH_M, TERRAIN_SHELTER_STEP,
};
use crate::source_files::{list_source_cells, read_source_cell};
use crate::{
    check_source, decode_edits, encode_edits, FoliageInputs, FoliageScatter, RoadCurve,
    ScatterExclusion, SourceLayer, SourceSet, SourceTile, TerrainCookError, TerrainEdit,
};

/// A leaf cell's cooked tile, the `"terrain"` payload.
pub const TERRAIN_TILE_STEP: &str = "euc.terrain.tile";
/// The source of a far tile, sampled from the leaf sources.
pub const TERRAIN_FAR_SOURCE_STEP: &str = "euc.terrain.far_source";
/// A far tile, the `"terrain_hlod"` payload.
pub const TERRAIN_FAR_STEP: &str = "euc.terrain.far";
/// A leaf cell's persistent foliage, the `"foliage"` payload.
pub const TERRAIN_FOLIAGE_STEP: &str = "euc.terrain.foliage";
/// The version of every terrain step. Bump it on any change to a step's output for the same
/// inputs, or to how an input is written.
pub const TERRAIN_STEP_VERSION: u32 = 1;

/// The raw form of a source tile: what [`source_tile_hash`] hashes and a far source step
/// outputs. Not a file format: it lives only in cache keys and entries.
const RAW_MAGIC: [u8; 4] = *b"MTSR";
const RAW_VERSION: u16 = 1;

/// Writes `tile` in the raw form: magic, version, cell bits `u64`, resolution `u16`, the
/// heights' `f32` bits, the layer count `u16` and each layer's id `u16` and weights, then the
/// hole flag count `u32` and the flags as bytes.
fn write_raw(tile: &SourceTile, out: &mut dyn FnMut(&[u8])) {
    out(&RAW_MAGIC);
    out(&RAW_VERSION.to_le_bytes());
    out(&tile.cell.to_bits().to_le_bytes());
    out(&tile.resolution.to_le_bytes());
    let mut row = Vec::with_capacity(usize::from(tile.resolution) * 4);
    for chunk in tile.heights.chunks(usize::from(tile.resolution).max(1)) {
        row.clear();
        for h in chunk {
            row.extend_from_slice(&h.to_bits().to_le_bytes());
        }
        out(&row);
    }
    out(&(tile.layers.len() as u16).to_le_bytes());
    for layer in &tile.layers {
        out(&layer.id.0.to_le_bytes());
        out(&layer.weights);
    }
    out(&(tile.holes.len() as u32).to_le_bytes());
    let holes: Vec<u8> = tile.holes.iter().map(|h| u8::from(*h)).collect();
    out(&holes);
}

fn encode_raw(tile: &SourceTile) -> Vec<u8> {
    let n = usize::from(tile.resolution);
    let mut bytes = Vec::with_capacity(24 + n * n * (4 + tile.layers.len()) + tile.holes.len());
    write_raw(tile, &mut |b| bytes.extend_from_slice(b));
    bytes
}

/// Reads the raw form, refusing anything [`write_raw`] cannot have written for a tile that
/// passes the cook's checks. Never panics or allocates more than the bytes hold.
fn decode_raw(bytes: &[u8]) -> Result<SourceTile, String> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != RAW_MAGIC || r.u16()? != RAW_VERSION {
        return Err("not a raw source tile of this version".into());
    }
    let cell = CellId::from_bits(r.u64()?);
    let resolution = r.u16()?;
    if resolution != 129 && resolution != 513 {
        return Err("a raw source tile's resolution is not 129 or 513".into());
    }
    let n = usize::from(resolution);
    let heights = r
        .take(n * n * 4)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_bits(u32::from_le_bytes(*b)))
        .collect();
    let count = usize::from(r.u16()?);
    let mut layers = Vec::new();
    for _ in 0..count {
        let id = TerrainLayerId(r.u16()?);
        layers.push(SourceLayer {
            id,
            weights: r.take(n * n)?.to_vec(),
        });
    }
    let holes = r.u32()? as usize;
    if holes != 0 && holes != (n - 1) * (n - 1) {
        return Err("a raw source tile's hole flags are not one a quad".into());
    }
    let holes = r.take(holes)?.iter().map(|b| *b != 0).collect();
    if r.at != bytes.len() {
        return Err("trailing bytes after a raw source tile".into());
    }
    Ok(SourceTile {
        cell,
        resolution,
        heights,
        layers,
        holes,
    })
}

/// The content hash of a source tile: BLAKE3 over its raw form (cell, resolution, height
/// bits, each layer's id and weights, hole flags). Two tiles have the same hash exactly when
/// they cook the same, whether they were read from files or edited in memory.
pub fn source_tile_hash(tile: &SourceTile) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    write_raw(tile, &mut |b| {
        hasher.update(b);
    });
    *hasher.finalize().as_bytes()
}

/// The source tiles a cached cook reads, a cell at a time, each named by its
/// [`source_tile_hash`].
pub trait TerrainSources: Sync {
    fn grid(&self) -> GridDesc;
    /// The cells with a source tile, ascending.
    fn cells(&self) -> Vec<CellId>;
    /// The hash of `cell`'s tile, or `None` when it has none.
    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]>;
    /// `cell`'s tile.
    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError>;
}

impl TerrainSources for SourceSet {
    fn grid(&self) -> GridDesc {
        *SourceSet::grid(self)
    }

    fn cells(&self) -> Vec<CellId> {
        SourceSet::cells(self).collect()
    }

    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]> {
        SourceSet::tile(self, cell).map(source_tile_hash)
    }

    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError> {
        SourceSet::tile(self, cell)
            .map(Cow::Borrowed)
            .ok_or(TerrainCookError::NoSource(cell))
    }
}

/// A folder of source tiles in TERR-20's layout, read a cell at a time. Opening reads and
/// checks every tile once and keeps only its hash, so a cook holds no more tiles than its
/// steps read at once, and a cook that hits the cache for every step reads each tile once.
#[derive(Clone, Debug)]
pub struct SourceDir {
    grid: GridDesc,
    cells: BTreeMap<CellId, (PathBuf, [u8; 32])>,
}

impl SourceDir {
    /// Reads every cell under `dir` as [`read_source_dir`](crate::read_source_dir) does and
    /// checks each tile against `grid` as [`SourceSet::new`] does.
    pub fn open(dir: &Path, grid: GridDesc) -> Result<SourceDir, TerrainCookError> {
        grid.validate()
            .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
        let mut cells = BTreeMap::new();
        for (cell, path) in list_source_cells(dir)? {
            let (tile, _) = read_source_cell(cell, &path)?;
            check_source(&grid, &tile)
                .map_err(|reason| TerrainCookError::BadSource { cell, reason })?;
            cells.insert(cell, (path, source_tile_hash(&tile)));
        }
        Ok(SourceDir { grid, cells })
    }
}

impl TerrainSources for SourceDir {
    fn grid(&self) -> GridDesc {
        self.grid
    }

    fn cells(&self) -> Vec<CellId> {
        self.cells.keys().copied().collect()
    }

    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]> {
        self.cells.get(&cell).map(|(_, hash)| *hash)
    }

    /// Reads the cell's files again. A tile whose files changed since the folder was opened
    /// is the step's to refuse: its hash is not the one keyed.
    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError> {
        let (path, _) = self
            .cells
            .get(&cell)
            .ok_or(TerrainCookError::NoSource(cell))?;
        let (tile, _) = read_source_cell(cell, path)?;
        check_source(&self.grid, &tile)
            .map_err(|reason| TerrainCookError::BadSource { cell, reason })?;
        Ok(Cow::Owned(tile))
    }
}

/// Which step a cell's payload came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TerrainStep {
    Tile,
    FarSource,
    Far,
    Foliage,
    Shelter,
}

impl TerrainStep {
    /// The step's name in cache keys and cook reports.
    pub fn name(self) -> &'static str {
        match self {
            TerrainStep::Tile => TERRAIN_TILE_STEP,
            TerrainStep::FarSource => TERRAIN_FAR_SOURCE_STEP,
            TerrainStep::Far => TERRAIN_FAR_STEP,
            TerrainStep::Foliage => TERRAIN_FOLIAGE_STEP,
            TerrainStep::Shelter => TERRAIN_SHELTER_STEP,
        }
    }
}

/// What a cached cook made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerrainCook {
    /// The `"terrain"` payloads (`MTRT`) of the cells asked for, ascending.
    pub tiles: Vec<(CellId, Vec<u8>)>,
    /// The `"terrain_hlod"` payloads (`MTRT`), by level, then ascending.
    pub far: Vec<(CellId, Vec<u8>)>,
    /// The `"foliage"` payloads (`MTFL`) of the cells asked for, ascending; a cell with no
    /// instances has an empty list.
    pub foliage: Vec<(CellId, Vec<u8>)>,
    /// The `"shelter"` payloads (`SHLT`) of the cells asked for, ascending, in a cook with
    /// [`TerrainCooker::with_shelter`].
    pub shelter: Vec<(CellId, Vec<u8>)>,
    /// The `"shelter"` payloads of data layers, by layer, then cell: whole masks, only of cells
    /// where the layer's is not the cell's own.
    pub shelter_layers: Vec<(DataLayerId, CellId, Vec<u8>)>,
    /// The cells where layers active together give another mask than a cook with all of them on,
    /// ascending, in a cook with [`TerrainCooker::with_shelter_check`].
    pub shelter_conflicts: Vec<ShelterConflict>,
    /// The steps cooked this time, in the order they ran (tiles, far sources and far tiles
    /// level by level, foliage, shelter, each layer's shelter, then the check's; ascending within
    /// each).
    pub rebuilt: Vec<(TerrainStep, CellId)>,
    /// Steps answered from the cache.
    pub cached: u32,
    /// Steps the double-cook sample checked.
    pub verified: u32,
}

/// The inputs of one step, owned.
type Inputs = Vec<(&'static str, Vec<u8>)>;

/// One spline as the cook keys and applies it.
struct Road {
    spline: SplineRoad,
    curve: RoadCurve,
    /// The leaf cells whose sources its conform can change.
    conform: BTreeSet<CellId>,
}

/// The foliage inputs as the cook keys them.
struct FoliagePlan<'a> {
    inputs: &'a FoliageInputs,
    /// The types, the rules and the world seed ([`encode_rules`]).
    rules: Vec<u8>,
    /// The whole world's widest spacing, which sets every cell's reach.
    spacing_m: f64,
    reach_m: f64,
    /// Whether a rule measures spline distance, and how far.
    spline_reach_m: Option<f64>,
}

/// Cooks a world's terrain payloads through a [`StepRunner`]: the asset pipeline's
/// (`Cooker::step_runner`), with its cache, shared cache, double-cook sample and host tag.
pub struct TerrainCooker<'a> {
    sources: &'a dyn TerrainSources,
    grid: GridDesc,
    roads: Vec<Road>,
    foliage: Option<FoliagePlan<'a>>,
    shelter: Option<ShelterPlan<'a>>,
    /// Each data layer's priority, in a cook that checks them against each other.
    check: Option<BTreeMap<DataLayerId, i16>>,
    runner: &'a StepRunner,
    far_levels: u8,
    workers: usize,
}

impl<'a> TerrainCooker<'a> {
    /// A cooker of `sources` with `splines` applied and `foliage` scattered, if any. Refuses
    /// two splines with one id and a spline or foliage input that does not validate. It cooks
    /// no far tiles until [`TerrainCooker::with_far_levels`] and runs on one thread.
    pub fn new(
        sources: &'a dyn TerrainSources,
        splines: &[SplineRoad],
        foliage: Option<&'a FoliageInputs>,
        runner: &'a StepRunner,
    ) -> Result<TerrainCooker<'a>, TerrainCookError> {
        let grid = sources.grid();
        grid.validate()
            .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
        let mut sorted: Vec<&SplineRoad> = splines.iter().collect();
        sorted.sort_by_key(|s| s.id);
        if sorted.windows(2).any(|pair| pair[0].id == pair[1].id) {
            return Err(TerrainCookError::BadEdit("two splines have the same id"));
        }
        let mut roads = Vec::with_capacity(sorted.len());
        let mut curves = Vec::with_capacity(sorted.len());
        for spline in sorted {
            let curve = RoadCurve::new(spline.clone())?;
            curves.push(curve.clone());
            roads.push(Road {
                spline: spline.clone(),
                conform: curve.conform_cells(&grid).into_iter().collect(),
                curve,
            });
        }
        let foliage = match foliage {
            None => None,
            Some(inputs) => {
                let scatter = FoliageScatter::new(
                    grid,
                    inputs.types.clone(),
                    inputs.rules.clone(),
                    inputs.seed,
                )?
                .with_roads(&curves)
                .with_exclusions(inputs.exclusions.clone())
                .with_placements(inputs.placements.clone())?;
                Some(FoliagePlan {
                    inputs,
                    rules: encode_rules(&inputs.types, &inputs.rules, inputs.seed),
                    spacing_m: scatter.max_spacing_m(),
                    reach_m: scatter.reach_m(),
                    spline_reach_m: scatter.spline_reach_m(),
                })
            }
        };
        Ok(TerrainCooker {
            sources,
            grid,
            roads,
            foliage,
            shelter: None,
            check: None,
            runner,
            far_levels: 0,
            workers: 1,
        })
    }

    /// Also cooks the far tiles of levels 1 to `levels` (at most the grid's top level and 7;
    /// a cook with more is refused).
    pub fn with_far_levels(mut self, levels: u8) -> Self {
        self.far_levels = levels;
        self
    }

    /// Also cooks each cell's shelter mask (TERR-39), under `inputs`, the cooker's foliage and
    /// its roads. Refuses a mesh or canopy that is not one, two of one id, and a layer that
    /// hides a mesh there is not.
    pub fn with_shelter(mut self, inputs: &'a ShelterInputs) -> Result<Self, TerrainCookError> {
        let types = self.foliage.as_ref().map_or(0, |f| f.inputs.types.len());
        self.shelter = Some(ShelterPlan::new(self.grid, inputs, types)?);
        Ok(self)
    }

    /// Also checks a cook with shelter for data layers whose masks do not add up (TERR-43): each
    /// cell that the states of two or more layers touch is cooked once more with all of them on
    /// and compared with what the running world makes of their masks, by the priorities the
    /// world's manifest gives them (0 for one not named). Two of three layers that disagree while
    /// all three agree are not found.
    pub fn with_shelter_check(mut self, priorities: BTreeMap<DataLayerId, i16>) -> Self {
        self.check = Some(priorities);
        self
    }

    /// Threads over the cells of one step kind. The output never depends on it.
    pub fn with_workers(mut self, workers: usize) -> Self {
        self.workers = workers.max(1);
        self
    }

    /// Cooks every payload of the world, or, with a `region` of leaf cells, the tiles and
    /// foliage of those cells and the far tiles within three far cells of them. Each payload
    /// whose inputs are in the cache is read from it; the bytes are the ones a whole-world
    /// cook gives, whatever region is asked for.
    pub fn cook(&self, region: Option<&[CellId]>) -> Result<TerrainCook, TerrainCookError> {
        Ok(self.run(region, false)?.0)
    }

    /// Cooks every step of the world twice past the cache, with one worker and then with
    /// several ([`StepRunner::double_cook`]), beside the normal cached cook that gives each
    /// step its inputs. Returns the steps whose two cooks differ: none, for a deterministic
    /// cook.
    pub fn double_cook(&self) -> Result<Vec<(TerrainStep, CellId)>, TerrainCookError> {
        Ok(self.run(None, true)?.1)
    }

    fn run(
        &self,
        region: Option<&[CellId]>,
        double: bool,
    ) -> Result<(TerrainCook, Vec<(TerrainStep, CellId)>), TerrainCookError> {
        let all: BTreeSet<CellId> = self.sources.cells().into_iter().collect();
        let asked: BTreeSet<CellId> = match region {
            None => all.clone(),
            Some(cells) => {
                for cell in cells {
                    if cell.level() != 0 || cell.slab() != 0 || !self.grid.contains_cell(*cell) {
                        return Err(TerrainCookError::BadGrid(format!(
                            "{cell} is not a leaf cell of the grid"
                        )));
                    }
                }
                cells.iter().copied().filter(|c| all.contains(c)).collect()
            }
        };
        if self.far_levels > 0 {
            far_grid(&self.grid, self.far_levels)?;
        }
        let mut cook = TerrainCook::default();
        let mut mismatches = Vec::new();
        let mut hashes = BTreeMap::new();

        // Foliage: the cells asked for and those whose crowns reach over them.
        let crowns_m = self.crown_reach_m();
        let mut foliage_cells = asked.clone();
        if let Some(reach) = crowns_m {
            for cell in &asked {
                foliage_cells.extend(self.cells_near(*cell, reach, &all));
            }
        }
        // Tiles: the cells asked for, the ground that foliage reads and that around a mask.
        let mut tile_cells = asked.clone();
        if let Some(plan) = &self.foliage {
            for cell in &foliage_cells {
                tile_cells.extend(self.cells_near(*cell, plan.reach_m, &all));
            }
        }
        if self.shelter.is_some() {
            for cell in &asked {
                tile_cells.extend(self.cells_near(*cell, GROUND_REACH_M, &all));
            }
        }
        let tile_cells: Vec<CellId> = tile_cells.into_iter().collect();
        let mut wanted = BTreeSet::new();
        for cell in &tile_cells {
            wanted.extend(self.within_two(*cell, &all));
        }
        self.hash(&wanted, &mut hashes);
        let step = TileStep {
            sources: self.sources,
        };
        let tiles = self.run_kind(
            TerrainStep::Tile,
            &step,
            &tile_cells,
            |cell| self.tile_inputs(cell, &all, &hashes),
            double,
            &mut cook,
            &mut mismatches,
        )?;
        let tiles: BTreeMap<CellId, Vec<u8>> = tile_cells.into_iter().zip(tiles).collect();

        // Far tiles, level by level.
        for level in 1..=self.far_levels {
            let under: BTreeSet<(u32, u32)> = all
                .iter()
                .map(|c| (c.x() >> level, c.y() >> level))
                .collect();
            let far_cells: Vec<(u32, u32)> = match region {
                None => under.iter().copied().collect(),
                Some(_) => {
                    let near: BTreeSet<(i64, i64)> = asked
                        .iter()
                        .map(|c| (i64::from(c.x() >> level), i64::from(c.y() >> level)))
                        .collect();
                    under
                        .iter()
                        .copied()
                        .filter(|(x, y)| {
                            near.iter().any(|(nx, ny)| {
                                (i64::from(*x) - nx).abs() <= 3 && (i64::from(*y) - ny).abs() <= 3
                            })
                        })
                        .collect()
                }
            };
            if far_cells.is_empty() {
                continue;
            }
            // The far sources of the far cells within two of those.
            let mut source_cells = BTreeSet::new();
            for (x, y) in &far_cells {
                for (nx, ny) in within(i64::from(*x), i64::from(*y), 2) {
                    let (Ok(nx), Ok(ny)) = (u32::try_from(nx), u32::try_from(ny)) else {
                        continue;
                    };
                    if under.contains(&(nx, ny)) {
                        source_cells.insert((nx, ny));
                    }
                }
            }
            let mut source_cells: Vec<CellId> = source_cells
                .into_iter()
                .filter_map(|(x, y)| CellId::new(level, x, y, 0))
                .collect();
            source_cells.sort();
            let mut wanted = BTreeSet::new();
            for cell in &source_cells {
                wanted.extend(self.far_leaves(*cell, &all));
            }
            self.hash(&wanted, &mut hashes);
            let step = FarSourceStep {
                sources: self.sources,
            };
            let far_sources = self.run_kind(
                TerrainStep::FarSource,
                &step,
                &source_cells,
                |cell| self.far_source_inputs(cell, &all, &hashes),
                double,
                &mut cook,
                &mut mismatches,
            )?;
            let far_sources: BTreeMap<(u32, u32), Vec<u8>> = source_cells
                .iter()
                .map(|c| (c.x(), c.y()))
                .zip(far_sources)
                .filter(|(_, bytes)| !bytes.is_empty())
                .collect();
            let mut far_cells: Vec<CellId> = far_cells
                .into_iter()
                .filter(|xy| far_sources.contains_key(xy))
                .filter_map(|(x, y)| CellId::new(level, x, y, 0))
                .collect();
            // Ascending by cell, as `cook_far` gives them.
            far_cells.sort();
            let far = self.run_kind(
                TerrainStep::Far,
                &FarStep,
                &far_cells,
                |cell| Ok(self.far_inputs(cell, &far_sources)),
                double,
                &mut cook,
                &mut mismatches,
            )?;
            cook.far.extend(far_cells.into_iter().zip(far));
        }

        // Foliage.
        if let Some(plan) = &self.foliage {
            let cells: Vec<CellId> = foliage_cells.into_iter().collect();
            let step = FoliageStep {
                inputs: plan.inputs,
            };
            let foliage = self.run_kind(
                TerrainStep::Foliage,
                &step,
                &cells,
                |cell| Ok(self.foliage_inputs(plan, cell, &all, &tiles)),
                double,
                &mut cook,
                &mut mismatches,
            )?;
            cook.foliage = cells.into_iter().zip(foliage).collect();
        }

        // Shelter: the cells' own masks, then each data layer's where it can differ.
        if let Some(plan) = &self.shelter {
            let mut lists = BTreeMap::new();
            if crowns_m.is_some() {
                for (cell, bytes) in &cook.foliage {
                    let list = FoliageCellData::decode(bytes).map_err(TerrainCookError::Foliage)?;
                    lists.insert(*cell, list);
                }
            }
            let cells: Vec<CellId> = asked.iter().copied().collect();
            let inputs = |cell: CellId, layers: &[usize]| {
                let near = match crowns_m {
                    Some(reach) => self.cells_near(cell, reach, &all),
                    None => Vec::new(),
                };
                let crowns = plan.crowns(cell, near.iter().filter_map(|c| lists.get(c)));
                let roofs = plan.roofs(cell, layers);
                Ok(self.shelter_inputs(cell, &all, &tiles, roofs, crowns))
            };
            let masks = self.run_kind(
                TerrainStep::Shelter,
                &ShelterStep,
                &cells,
                |cell| inputs(cell, &[]),
                double,
                &mut cook,
                &mut mismatches,
            )?;
            cook.shelter = cells.into_iter().zip(masks).collect();
            let own: BTreeMap<CellId, Vec<u8>> = cook.shelter.iter().cloned().collect();
            for at in 0..plan.layer_count() {
                let (layer, touched) = plan.layer(at);
                let cells: Vec<CellId> = touched.intersection(&asked).copied().collect();
                let masks = self.run_kind(
                    TerrainStep::Shelter,
                    &ShelterStep,
                    &cells,
                    |cell| inputs(cell, &[at]),
                    double,
                    &mut cook,
                    &mut mismatches,
                )?;
                cook.shelter_layers.extend(
                    cells
                        .into_iter()
                        .zip(masks)
                        .filter(|(cell, mask)| own.get(cell) != Some(mask))
                        .map(|(cell, mask)| (layer, cell, mask)),
                );
            }
            if let Some(priorities) = &self.check {
                let mut shared = plan.shared_cells();
                shared.retain(|cell, _| asked.contains(cell));
                let cells: Vec<CellId> = shared.keys().copied().collect();
                let masks = self.run_kind(
                    TerrainStep::Shelter,
                    &ShelterStep,
                    &cells,
                    |cell| inputs(cell, &shared[&cell]),
                    double,
                    &mut cook,
                    &mut mismatches,
                )?;
                let mut by_cell: BTreeMap<CellId, Vec<(DataLayerId, &[u8])>> = BTreeMap::new();
                for (layer, cell, mask) in &cook.shelter_layers {
                    by_cell.entry(*cell).or_default().push((*layer, mask));
                }
                let decode = |bytes: &[u8]| {
                    ShelterMask::decode(bytes)
                        .map_err(|err| TerrainCookError::Shelter(err.to_string()))
                };
                let mut conflicts = Vec::new();
                for (cell, all_on) in cells.into_iter().zip(masks) {
                    // As the running world has them: only the masks that were written.
                    let mut written = Vec::new();
                    for (layer, mask) in by_cell.get(&cell).into_iter().flatten() {
                        let priority = priorities.get(layer).copied().unwrap_or(0);
                        written.push((*layer, priority, decode(mask)?));
                    }
                    let written: Vec<_> = written.iter().map(|(l, p, m)| (*l, *p, m)).collect();
                    let base = own.get(&cell).map(|mask| decode(mask)).transpose()?;
                    let Some(active) = active_shelter(base.as_ref(), &written) else {
                        continue;
                    };
                    let texels = texels_apart(&active, &decode(&all_on)?);
                    if texels > 0 {
                        let layers = shared[&cell].iter().map(|at| plan.layer(*at).0).collect();
                        conflicts.push(ShelterConflict {
                            cell,
                            layers,
                            texels,
                        });
                    }
                }
                cook.shelter_conflicts = conflicts;
            }
        }
        cook.foliage.retain(|(cell, _)| asked.contains(cell));
        cook.tiles = tiles
            .into_iter()
            .filter(|(cell, _)| asked.contains(cell))
            .collect();
        Ok((cook, mismatches))
    }

    /// How far a tree's crown reaches over the ground, in a cook with crowns.
    fn crown_reach_m(&self) -> Option<f64> {
        let plan = self.shelter.as_ref().filter(|plan| plan.has_canopies())?;
        let inputs = self.foliage.as_ref()?.inputs;
        let mut largest: Vec<f32> = inputs.types.iter().map(|t| t.scale_range.1).collect();
        for placement in &inputs.placements {
            if let Some(scale) = largest.get_mut(usize::from(placement.type_index)) {
                *scale = scale.max(placement.scale);
            }
        }
        Some(plan.canopy_reach_m(&largest))
    }

    /// Runs one kind of step over `cells` on the cooker's workers and gives each output in
    /// cell order. The first error in cell order wins, whatever the thread count.
    #[allow(clippy::too_many_arguments)]
    fn run_kind(
        &self,
        kind: TerrainStep,
        step: &dyn CookStep,
        cells: &[CellId],
        inputs: impl Fn(CellId) -> Result<Inputs, TerrainCookError> + Sync,
        double: bool,
        cook: &mut TerrainCook,
        mismatches: &mut Vec<(TerrainStep, CellId)>,
    ) -> Result<Vec<Vec<u8>>, TerrainCookError> {
        let results = par_map(self.workers, cells, |cell| {
            let owned = inputs(*cell)?;
            let mut step_inputs = StepInputs::new();
            for (name, bytes) in &owned {
                step_inputs = step_inputs.with(name, bytes);
            }
            let failed = |err: euc_ddc::StepError| TerrainCookError::Step {
                cell: *cell,
                reason: err.to_string(),
            };
            let same = if double {
                Some(
                    self.runner
                        .double_cook(step, &step_inputs)
                        .map_err(failed)?
                        .same(),
                )
            } else {
                None
            };
            let out: StepOutput = self.runner.run(step, &step_inputs).map_err(failed)?;
            Ok::<_, TerrainCookError>((out, same))
        });
        let mut outputs = Vec::with_capacity(cells.len());
        for (cell, result) in cells.iter().zip(results) {
            let (out, same) = result?;
            if out.cache_hit {
                cook.cached += 1;
            } else {
                cook.rebuilt.push((kind, *cell));
            }
            if out.verified == Some(true) {
                cook.verified += 1;
            }
            if same == Some(false) {
                mismatches.push((kind, *cell));
            }
            outputs.push(out.bytes);
        }
        Ok(outputs)
    }

    /// Hashes the tiles of `cells` that `hashes` lacks, on the cooker's workers.
    fn hash(&self, cells: &BTreeSet<CellId>, hashes: &mut BTreeMap<CellId, [u8; 32]>) {
        let missing: Vec<CellId> = cells
            .iter()
            .copied()
            .filter(|c| !hashes.contains_key(c))
            .collect();
        let found = par_map(self.workers, &missing, |cell| self.sources.tile_hash(*cell));
        for (cell, hash) in missing.into_iter().zip(found) {
            if let Some(hash) = hash {
                hashes.insert(cell, hash);
            }
        }
    }

    /// The cells with a source within two cells of `cell`, ascending: what its tile reads.
    fn within_two(&self, cell: CellId, all: &BTreeSet<CellId>) -> Vec<CellId> {
        let mut out: Vec<CellId> = within(i64::from(cell.x()), i64::from(cell.y()), 2)
            .filter_map(|(x, y)| leaf(x, y))
            .filter(|c| all.contains(c))
            .collect();
        out.sort();
        out
    }

    /// The leaf cells with a source that the far source of `cell` reads, ascending.
    fn far_leaves(&self, cell: CellId, all: &BTreeSet<CellId>) -> Vec<CellId> {
        let (xs, ys) = far_source_leaves(cell.level(), cell.x(), cell.y());
        let mut out = Vec::new();
        for y in ys[0]..=ys[1] {
            for x in xs[0]..=xs[1] {
                if let Some(c) = leaf(x, y).filter(|c| all.contains(c)) {
                    out.push(c);
                }
            }
        }
        out.sort();
        out
    }

    /// The leaf cells with a source that meet `cell` grown by `reach_m`, ascending.
    fn cells_near(&self, cell: CellId, reach_m: f64, all: &BTreeSet<CellId>) -> Vec<CellId> {
        let region = grown(cell.bounds(&self.grid), reach_m);
        let mut out: Vec<CellId> = self
            .grid
            .cell_range(0, region)
            .filter(|c| all.contains(c))
            .collect();
        out.sort();
        out
    }

    fn tile_inputs(
        &self,
        cell: CellId,
        all: &BTreeSet<CellId>,
        hashes: &BTreeMap<CellId, [u8; 32]>,
    ) -> Result<Inputs, TerrainCookError> {
        let near = self.within_two(cell, all);
        let sources = encode_hashes(&near, hashes)?;
        let roads: Vec<TerrainEdit> = self
            .roads
            .iter()
            .filter(|road| near.iter().any(|c| road.conform.contains(c)))
            .map(|road| TerrainEdit::PlaceSpline(road.spline.clone()))
            .collect();
        Ok(vec![
            ("cell", encode_cell(&self.grid, cell)),
            ("roads", encode_edits(&roads)),
            ("sources", sources),
        ])
    }

    fn far_source_inputs(
        &self,
        cell: CellId,
        all: &BTreeSet<CellId>,
        hashes: &BTreeMap<CellId, [u8; 32]>,
    ) -> Result<Inputs, TerrainCookError> {
        let leaves = self.far_leaves(cell, all);
        Ok(vec![
            ("cell", encode_cell(&self.grid, cell)),
            ("sources", encode_hashes(&leaves, hashes)?),
        ])
    }

    fn far_inputs(&self, cell: CellId, far_sources: &BTreeMap<(u32, u32), Vec<u8>>) -> Inputs {
        let mut near: Vec<(u32, u32)> = within(i64::from(cell.x()), i64::from(cell.y()), 2)
            .filter_map(|(x, y)| Some((u32::try_from(x).ok()?, u32::try_from(y).ok()?)))
            .filter(|xy| far_sources.contains_key(xy))
            .collect();
        near.sort_by_key(|(x, y)| (*y, *x));
        let mut bytes = Vec::new();
        for xy in near {
            let raw = &far_sources[&xy];
            bytes.extend_from_slice(&xy.0.to_le_bytes());
            bytes.extend_from_slice(&xy.1.to_le_bytes());
            bytes.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            bytes.extend_from_slice(raw);
        }
        vec![
            ("cell", encode_cell(&self.grid, cell)),
            ("far_sources", bytes),
        ]
    }

    fn shelter_inputs(
        &self,
        cell: CellId,
        all: &BTreeSet<CellId>,
        tiles: &BTreeMap<CellId, Vec<u8>>,
        roofs: Vec<u8>,
        crowns: Vec<u8>,
    ) -> Inputs {
        let region = cell.bounds(&self.grid);
        let roads: Vec<TerrainEdit> = self
            .roads
            .iter()
            .filter(|road| is_paved(&road.curve))
            .filter(|road| {
                let reach = profile_reach_m(&road.curve) + GROUND_REACH_M;
                overlaps(&grown(road.curve.bounds(), reach), &region)
            })
            .map(|road| TerrainEdit::PlaceSpline(road.spline.clone()))
            .collect();
        vec![
            ("cell", encode_cell(&self.grid, cell)),
            ("crowns", crowns),
            ("ground", self.ground(cell, GROUND_REACH_M, all, tiles)),
            ("roads", encode_edits(&roads)),
            ("roofs", roofs),
        ]
    }

    /// The cooked tiles that meet `cell` grown by `reach_m`, ascending, each after its cell
    /// `u64` and its length `u32`.
    fn ground(
        &self,
        cell: CellId,
        reach_m: f64,
        all: &BTreeSet<CellId>,
        tiles: &BTreeMap<CellId, Vec<u8>>,
    ) -> Vec<u8> {
        let mut ground = Vec::new();
        for near in self.cells_near(cell, reach_m, all) {
            if let Some(bytes) = tiles.get(&near) {
                ground.extend_from_slice(&near.to_bits().to_le_bytes());
                ground.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                ground.extend_from_slice(bytes);
            }
        }
        ground
    }

    fn foliage_inputs(
        &self,
        plan: &FoliagePlan<'_>,
        cell: CellId,
        all: &BTreeSet<CellId>,
        tiles: &BTreeMap<CellId, Vec<u8>>,
    ) -> Inputs {
        let region = grown(cell.bounds(&self.grid), plan.reach_m);
        let inside = |x: f64, z: f64| {
            x >= region.min.0.x && x <= region.max.0.x && z >= region.min.0.z && z <= region.max.0.z
        };
        let placements: Vec<_> = plan
            .inputs
            .placements
            .iter()
            .filter(|p| inside(p.position.0.x, p.position.0.z))
            .cloned()
            .collect();
        let exclusions: Vec<TerrainEdit> = plan
            .inputs
            .exclusions
            .iter()
            .filter(|zone| {
                zone.max[0] >= region.min.0.x
                    && zone.min[0] <= region.max.0.x
                    && zone.max[1] >= region.min.0.z
                    && zone.min[1] <= region.max.0.z
            })
            .map(|zone| TerrainEdit::EraseFoliage(*zone))
            .collect();
        let roads: Vec<TerrainEdit> = match plan.spline_reach_m {
            None => Vec::new(),
            Some(reach) => self
                .roads
                .iter()
                .filter(|road| overlaps(&grown(road.curve.bounds(), reach), &region))
                .map(|road| TerrainEdit::PlaceSpline(road.spline.clone()))
                .collect(),
        };
        let ground = self.ground(cell, plan.reach_m, all, tiles);
        vec![
            ("cell", encode_cell(&self.grid, cell)),
            ("exclusions", encode_edits(&exclusions)),
            ("ground", ground),
            (
                "placements",
                encode_edits(&[TerrainEdit::PlaceFoliage(placements)]),
            ),
            ("roads", encode_edits(&roads)),
            ("rules", plan.rules.clone()),
            ("spacing", plan.spacing_m.to_bits().to_le_bytes().to_vec()),
        ]
    }
}

/// `items` mapped on up to `workers` threads, in input order.
fn par_map<T: Sync, R: Send>(workers: usize, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = workers.min(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let chunk = items.len().div_ceil(workers);
    let f = &f;
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().map(f).collect::<Vec<R>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| match handle.join() {
                Ok(part) => part,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

/// The cells within `r` of `(x, y)` on both axes, row by row.
fn within(x: i64, y: i64, r: i64) -> impl Iterator<Item = (i64, i64)> {
    (y - r..=y + r).flat_map(move |ny| (x - r..=x + r).map(move |nx| (nx, ny)))
}

fn leaf(x: i64, y: i64) -> Option<CellId> {
    CellId::new(0, u32::try_from(x).ok()?, u32::try_from(y).ok()?, 0)
}

fn grown(b: DAabb, m: f64) -> DAabb {
    DAabb {
        min: WorldPos(DVec3::new(b.min.0.x - m, b.min.0.y, b.min.0.z - m)),
        max: WorldPos(DVec3::new(b.max.0.x + m, b.max.0.y, b.max.0.z + m)),
    }
}

fn overlaps(a: &DAabb, b: &DAabb) -> bool {
    a.min.0.x <= b.max.0.x
        && a.max.0.x >= b.min.0.x
        && a.min.0.z <= b.max.0.z
        && a.max.0.z >= b.min.0.z
}

/// The grid and the cell: leaf size `f64`, levels `u8`, size log2 `u8`, slab height `f64`,
/// cell bits `u64`.
fn encode_cell(grid: &GridDesc, cell: CellId) -> Vec<u8> {
    let mut out = Vec::with_capacity(26);
    out.extend_from_slice(&grid.leaf_size_m.to_bits().to_le_bytes());
    out.push(grid.levels);
    out.push(grid.size_log2());
    out.extend_from_slice(&grid.slab_height_m.to_bits().to_le_bytes());
    out.extend_from_slice(&cell.to_bits().to_le_bytes());
    out
}

pub(crate) fn decode_cell(bytes: &[u8]) -> Result<(GridDesc, CellId), String> {
    let mut r = Reader { bytes, at: 0 };
    let leaf = f64::from_bits(r.u64()?);
    let levels = r.u8()?;
    let size_log2 = r.u8()?;
    let slab = f64::from_bits(r.u64()?);
    let cell = CellId::from_bits(r.u64()?);
    let grid = GridDesc::new(leaf, levels, size_log2, slab).map_err(|err| err.to_string())?;
    if !grid.contains_cell(cell) {
        return Err(format!("{cell} is not a cell of the grid"));
    }
    Ok((grid, cell))
}

/// Each cell's x `u32`, y `u32` and tile hash, in the order given.
fn encode_hashes(
    cells: &[CellId],
    hashes: &BTreeMap<CellId, [u8; 32]>,
) -> Result<Vec<u8>, TerrainCookError> {
    let mut out = Vec::with_capacity(cells.len() * 40);
    for cell in cells {
        let hash = hashes.get(cell).ok_or(TerrainCookError::NoSource(*cell))?;
        out.extend_from_slice(&cell.x().to_le_bytes());
        out.extend_from_slice(&cell.y().to_le_bytes());
        out.extend_from_slice(hash);
    }
    Ok(out)
}

fn decode_hashes(bytes: &[u8]) -> Result<Vec<(CellId, [u8; 32])>, String> {
    if !bytes.len().is_multiple_of(40) {
        return Err("a source hash list is not whole entries".into());
    }
    bytes
        .as_chunks::<40>()
        .0
        .iter()
        .map(|entry| {
            let x = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
            let y = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
            let cell = CellId::new(0, x, y, 0).ok_or("a source hash names no cell")?;
            let mut hash = [0; 32];
            hash.copy_from_slice(&entry[8..]);
            Ok((cell, hash))
        })
        .collect()
}

/// Fetches `cell`'s tile and refuses it unless it has the hash the step was keyed with.
fn fetch<'s>(
    sources: &'s dyn TerrainSources,
    cell: CellId,
    hash: &[u8; 32],
) -> Result<Cow<'s, SourceTile>, String> {
    let tile = sources.tile(cell).map_err(|err| err.to_string())?;
    if source_tile_hash(&tile) != *hash {
        return Err(format!(
            "the source of {cell} is not the one this step was keyed with: it changed during the cook"
        ));
    }
    Ok(tile)
}

pub(crate) fn decode_roads(bytes: &[u8]) -> Result<Vec<RoadCurve>, String> {
    let edits = decode_edits(bytes).map_err(|err| err.to_string())?;
    edits
        .into_iter()
        .map(|edit| match edit {
            TerrainEdit::PlaceSpline(spline) => {
                RoadCurve::new(spline).map_err(|err| err.to_string())
            }
            _ => Err("the roads input holds an edit that is not a spline".to_string()),
        })
        .collect()
}

/// The leaf tile cook of one cell, from the sources within two cells with the roads applied.
struct TileStep<'a> {
    sources: &'a dyn TerrainSources,
}

impl CookStep for TileStep<'_> {
    fn name(&self) -> &'static str {
        TERRAIN_TILE_STEP
    }

    fn version(&self) -> u32 {
        TERRAIN_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (grid, cell) = decode_cell(ctx.input("cell")?)?;
        let roads = decode_roads(ctx.input("roads")?)?;
        let mut tiles = Vec::new();
        for (near, hash) in decode_hashes(ctx.input("sources")?)? {
            tiles.push(fetch(self.sources, near, &hash)?.into_owned());
        }
        let mut region = SourceSet::new(grid, tiles).map_err(|err| err.to_string())?;
        region.apply_roads(&roads);
        let tile = region.cook(cell).map_err(|err| err.to_string())?;
        Ok(tile.encode())
    }
}

/// The source of one far tile, built a leaf tile at a time.
struct FarSourceStep<'a> {
    sources: &'a dyn TerrainSources,
}

impl CookStep for FarSourceStep<'_> {
    fn name(&self) -> &'static str {
        TERRAIN_FAR_SOURCE_STEP
    }

    fn version(&self) -> u32 {
        TERRAIN_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (grid, cell) = decode_cell(ctx.input("cell")?)?;
        far_grid(&grid, cell.level()).map_err(|err| err.to_string())?;
        let leaves: BTreeMap<CellId, [u8; 32]> =
            decode_hashes(ctx.input("sources")?)?.into_iter().collect();
        let exists = |x: i64, y: i64| leaf(x, y).is_some_and(|c| leaves.contains_key(&c));
        let mut fetch_one = |near: CellId| {
            let hash = leaves.get(&near).ok_or(TerrainCookError::NoSource(near))?;
            fetch(self.sources, near, hash)
                .map_err(|reason| TerrainCookError::Step { cell: near, reason })
        };
        let tile = far_source(cell.level(), cell.x(), cell.y(), &exists, &mut fetch_one)
            .map_err(|err| err.to_string())?;
        Ok(tile.as_ref().map(encode_raw).unwrap_or_default())
    }
}

/// One far tile, cooked from the far sources within two far cells.
struct FarStep;

impl CookStep for FarStep {
    fn name(&self) -> &'static str {
        TERRAIN_FAR_STEP
    }

    fn version(&self) -> u32 {
        TERRAIN_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (grid, cell) = decode_cell(ctx.input("cell")?)?;
        let level = cell.level();
        let far = far_grid(&grid, level).map_err(|err| err.to_string())?;
        let bytes = ctx.input("far_sources")?;
        let mut r = Reader { bytes, at: 0 };
        let mut tiles = Vec::new();
        while r.at < bytes.len() {
            let (x, y) = (r.u32()?, r.u32()?);
            let len = r.u32()? as usize;
            let tile = decode_raw(r.take(len)?)?;
            if (tile.cell.x(), tile.cell.y(), tile.cell.level()) != (x, y, 0) {
                return Err("a far source is not the cell it is listed for".into());
            }
            tiles.push(tile);
        }
        let set = SourceSet::new(far, tiles).map_err(|err| err.to_string())?;
        let leaf_cell = CellId::new(0, cell.x(), cell.y(), 0).ok_or("a far cell fits no id")?;
        let tile = set.cook(leaf_cell).map_err(|err| err.to_string())?;
        Ok(far_tile(tile, level)
            .map_err(|err| err.to_string())?
            .encode())
    }
}

/// One cell's persistent foliage, from the cooked ground within the scatter's reach.
struct FoliageStep<'a> {
    inputs: &'a FoliageInputs,
}

impl CookStep for FoliageStep<'_> {
    fn name(&self) -> &'static str {
        TERRAIN_FOLIAGE_STEP
    }

    fn version(&self) -> u32 {
        TERRAIN_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (grid, cell) = decode_cell(ctx.input("cell")?)?;
        // The types and rules are read from the step, so check they are the ones keyed.
        let rules = ctx.input("rules")?;
        if rules != encode_rules(&self.inputs.types, &self.inputs.rules, self.inputs.seed) {
            return Err(
                "the foliage types and rules are not the ones this step was keyed with".into(),
            );
        }
        let spacing: [u8; 8] = ctx
            .input("spacing")?
            .try_into()
            .map_err(|_| "the spacing input is not one f64")?;
        let spacing = f64::from_le_bytes(spacing);
        let roads = decode_roads(ctx.input("roads")?)?;
        let mut placements = Vec::new();
        for edit in decode_edits(ctx.input("placements")?).map_err(|err| err.to_string())? {
            match edit {
                TerrainEdit::PlaceFoliage(list) => placements.extend(list),
                _ => return Err("the placements input holds another edit".into()),
            }
        }
        let mut exclusions: Vec<ScatterExclusion> = Vec::new();
        for edit in decode_edits(ctx.input("exclusions")?).map_err(|err| err.to_string())? {
            match edit {
                TerrainEdit::EraseFoliage(zone) => exclusions.push(zone),
                _ => return Err("the exclusions input holds another edit".into()),
            }
        }
        let mut ground = Terrain::new(grid);
        let bytes = ctx.input("ground")?;
        let mut r = Reader { bytes, at: 0 };
        while r.at < bytes.len() {
            let _cell = r.u64()?;
            let len = r.u32()? as usize;
            let tile = HeightfieldTile::decode(r.take(len)?).map_err(|err| err.to_string())?;
            ground.insert_tile(tile).map_err(|err| err.to_string())?;
        }
        let scatter = FoliageScatter::new(
            grid,
            self.inputs.types.clone(),
            self.inputs.rules.clone(),
            self.inputs.seed,
        )
        .map_err(|err| err.to_string())?
        .with_roads(&roads)
        .with_exclusions(exclusions)
        .with_placements(placements)
        .map_err(|err| err.to_string())?
        .with_spacing_floor(spacing);
        let data: FoliageCellData = scatter
            .cook_cell(&ground, cell)
            .map_err(|err| err.to_string())?;
        Ok(data.encode())
    }
}

/// The foliage types, the scatter rules and the world seed, every field, little-endian.
fn encode_rules(types: &[FoliageType], rules: &[ScatterRule], seed: u64) -> Vec<u8> {
    let mut out = Vec::new();
    let f32s = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_bits().to_le_bytes());
    let curve = |out: &mut Vec<u8>, c: &DensityCurve| {
        out.extend_from_slice(&(c.points().len() as u32).to_le_bytes());
        for [x, y] in c.points() {
            out.extend_from_slice(&x.to_bits().to_le_bytes());
            out.extend_from_slice(&y.to_bits().to_le_bytes());
        }
    };
    out.extend_from_slice(&seed.to_le_bytes());
    out.extend_from_slice(&(types.len() as u32).to_le_bytes());
    for t in types {
        out.extend_from_slice(&(t.name.len() as u32).to_le_bytes());
        out.extend_from_slice(t.name.as_bytes());
        out.push(match t.tier {
            FoliageTier::GroundCover => 0,
            FoliageTier::Persistent => 1,
        });
        f32s(&mut out, t.scale_range.0);
        f32s(&mut out, t.scale_range.1);
        f32s(&mut out, t.align_to_normal);
        f32s(&mut out, t.min_spacing_m);
        f32s(&mut out, t.cull_distance_m);
        out.push(match t.collision {
            CollisionClass::None => 0,
            CollisionClass::Soft => 1,
            CollisionClass::Solid => 2,
        });
        out.push(match t.shadows {
            ShadowMode::None => 0,
            ShadowMode::Near => 1,
            ShadowMode::All => 2,
        });
    }
    out.extend_from_slice(&(rules.len() as u32).to_le_bytes());
    for rule in rules {
        out.extend_from_slice(&rule.type_index.to_le_bytes());
        f32s(&mut out, rule.density_per_m2);
        out.extend_from_slice(&(rule.layer_weights.len() as u32).to_le_bytes());
        for (layer, c) in &rule.layer_weights {
            out.extend_from_slice(&layer.0.to_le_bytes());
            curve(&mut out, c);
        }
        curve(&mut out, &rule.slope_deg);
        curve(&mut out, &rule.altitude_m);
        match &rule.spline_distance {
            None => out.push(0),
            Some((kind, c)) => {
                out.push(1);
                out.push(match kind {
                    SplineKind::Road => 0,
                    SplineKind::River => 1,
                    SplineKind::Path => 2,
                    SplineKind::Rail => 3,
                });
                curve(&mut out, c);
            }
        }
        match &rule.noise {
            None => out.push(0),
            Some(noise) => {
                out.push(1);
                out.extend_from_slice(&noise.seed.to_le_bytes());
                f32s(&mut out, noise.scale_m);
                curve(&mut out, &noise.curve);
            }
        }
        out.extend_from_slice(&rule.seed.to_le_bytes());
    }
    out
}

/// A little-endian reader that refuses to read past the end.
pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or("an input ends early")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, String> {
        let mut out = [0; 8];
        out.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile() -> SourceTile {
        let cell = CellId::new(0, 3, 5, 0).unwrap();
        let mut tile = SourceTile::from_fn(cell, 129, |i, j| (i as f32) * 0.25 - (j as f32));
        tile.heights[7] = -0.0;
        tile.layers.push(SourceLayer {
            id: TerrainLayerId(4),
            weights: (0..129 * 129).map(|k| (k % 251) as u8).collect(),
        });
        tile.holes = (0..128 * 128).map(|k| k % 97 == 0).collect();
        tile
    }

    #[test]
    fn the_raw_form_round_trips_and_refuses_damage() {
        let tile = tile();
        let raw = encode_raw(&tile);
        let back = decode_raw(&raw).unwrap();
        assert_eq!(back, tile);
        assert_eq!(back.heights[7].to_bits(), (-0.0f32).to_bits());
        let mut hashed = blake3::Hasher::new();
        hashed.update(&raw);
        assert_eq!(*hashed.finalize().as_bytes(), source_tile_hash(&tile));
        for len in (0..raw.len()).step_by(997) {
            assert!(decode_raw(&raw[..len]).is_err());
        }
        let mut longer = raw.clone();
        longer.push(0);
        assert!(decode_raw(&longer).is_err());
        let mut huge = raw.clone();
        huge[14..16].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(decode_raw(&huge).is_err());
    }

    #[test]
    fn a_hash_moves_with_every_part_of_a_tile() {
        let base = source_tile_hash(&tile());
        let mut changes: Vec<SourceTile> = Vec::new();
        let mut t = tile();
        t.heights[0] = f32::from_bits(t.heights[0].to_bits() ^ 1);
        changes.push(t);
        let mut t = tile();
        t.heights[7] = 0.0;
        changes.push(t);
        let mut t = tile();
        t.layers[0].weights[3] ^= 1;
        changes.push(t);
        let mut t = tile();
        t.layers[0].id = TerrainLayerId(5);
        changes.push(t);
        let mut t = tile();
        t.holes.clear();
        changes.push(t);
        let mut t = tile();
        t.cell = CellId::new(0, 3, 6, 0).unwrap();
        changes.push(t);
        for changed in &changes {
            assert_ne!(source_tile_hash(changed), base);
        }
    }

    #[test]
    fn cell_and_hash_inputs_round_trip() {
        let grid = GridDesc::new(128.0, 4, 6, 64.0).unwrap();
        let cell = CellId::new(2, 3, 1, 0).unwrap();
        assert_eq!(
            decode_cell(&encode_cell(&grid, cell)).unwrap(),
            (grid, cell)
        );
        assert!(decode_cell(&encode_cell(&grid, cell)[..20]).is_err());
        let far = CellId::new(0, 1000, 0, 0).unwrap();
        assert!(decode_cell(&encode_cell(&grid, far)).is_err());
        let cells = [
            CellId::new(0, 1, 2, 0).unwrap(),
            CellId::new(0, 3, 4, 0).unwrap(),
        ];
        let hashes: BTreeMap<CellId, [u8; 32]> =
            cells.iter().map(|c| (*c, [c.x() as u8; 32])).collect();
        let bytes = encode_hashes(&cells, &hashes).unwrap();
        assert_eq!(
            decode_hashes(&bytes).unwrap(),
            cells.iter().map(|c| (*c, hashes[c])).collect::<Vec<_>>()
        );
        assert!(decode_hashes(&bytes[..41]).is_err());
    }
}
