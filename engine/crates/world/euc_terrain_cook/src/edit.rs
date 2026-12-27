//! The editor data model (TERR-12): a world's authored terrain as a [`TerrainDocument`] that
//! takes [`TerrainEdit`]s, plain data commands (a brush stroke, an erosion, a spline placed or
//! removed, foliage placed or erased), keeps an undo and redo history of them, and knows which cooked
//! tiles and foliage lists an edit has made stale so a region can be cooked again.
//!
//! Edits change only the authored inputs: the float source tiles (module invariant 4), the
//! splines, and the foliage placements and exclusions. Roads are applied to a copy of the
//! sources when cooking (TERRAIN-D6), so removing a road gives the ground back as it was. An
//! edit is a pure function of the document and the command, in `f64` (and, for erosion, `f32`)
//! add, multiply, divide, round and square root, so the same history gives the same sources on any machine, and undo
//! puts back the exact prior values: a stroke keeps the prior source tile of every cell it
//! changed.
//!
//! The studio's brushes, gizmos and previews are its own; it drives this model, through the
//! `terrain_*` agent surface or directly. The history serialises with
//! [`encode_edits`](crate::encode_edits).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use euc_ddc::StepRunner;
use euc_math::{DAabb, DVec3, WorldPos};
use euc_terrain::{
    FoliageCellData, FoliageInstances, FoliagePlacement, FoliageType, HeightfieldTile, ScatterRule,
    SplineRoad, Terrain, TerrainLayer, TerrainLayerId, MAX_FOLIAGE_SCALE, MAX_TILE_LAYERS,
    MIN_FOLIAGE_SCALE,
};
use euc_world::{CellId, DataLayerId, GridDesc};

use crate::shelter::ShelterPlan;
use crate::{
    encode_edits, erode_sources, read_source_dir, write_source_dir, write_source_dir_in_content,
    FoliageScatter, RoadCurve, SaveReport, ScatterExclusion, SourceLayer, SourceMeta, SourceSet,
    SourceTile, TerrainCook, TerrainCookError, TerrainCooker, MAX_SOURCE_HEIGHT_M,
};
use crate::{ErodeRegion, Erosion, ShelterCanopy, ShelterInputs, ShelterMesh, ShelterState};

/// Most dabs a stroke may have.
pub const MAX_STROKE_SAMPLES: usize = 4096;
/// Greatest brush radius, in metres.
pub const MAX_BRUSH_RADIUS_M: f32 = 512.0;
/// Greatest strength of a raise or lower dab, in metres at full pressure.
pub const MAX_RAISE_PER_DAB_M: f32 = 64.0;
/// Most foliage placements one edit may add.
pub const MAX_EDIT_PLACEMENTS: usize = 4096;
/// Most edits the undo history keeps; the oldest is forgotten past it.
pub const MAX_UNDO: usize = 256;

/// What a brush does under its footprint.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BrushOp {
    /// Lifts the ground by `strength` metres a dab at full weight.
    Raise,
    /// Lowers the ground by `strength` metres a dab at full weight.
    Lower,
    /// Moves each sample towards the mean of its 3 × 3 neighbourhood (within its tile) by
    /// `strength` (0 to 1) a dab.
    Smooth,
    /// Moves the ground towards `height_m` by `strength` (0 to 1) a dab.
    Flatten { height_m: f32 },
    /// Paints `layer` in by `strength` (0 to 1) a dab, taking weight from the other layers.
    Paint { layer: TerrainLayerId },
    /// Cuts (`cut: true`) or fills the quads whose centre is under the brush.
    Hole { cut: bool },
    /// Erodes the stroke's footprint once (TERR-25): each sample moves towards where the
    /// erosion took it by the strongest dab's weight there, times `strength` (0 to 1).
    Erode(Erosion),
}

/// One dab of a stroke: a centre on the ground plane and a pressure from 0 to 1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StrokeSample {
    pub x: f64,
    pub z: f64,
    pub pressure: f32,
}

/// A brush stroke: one operation dabbed at each sample in turn (module spec, `BrushStroke`).
///
/// A dab's weight is 1 within `radius_m * (1 - falloff)` of its centre and falls to 0 at
/// `radius_m` along a smoothstep; it is multiplied by `strength` and the sample's pressure.
#[derive(Clone, PartialEq, Debug)]
pub struct BrushStroke {
    pub op: BrushOp,
    pub samples: Vec<StrokeSample>,
    pub radius_m: f32,
    /// 0 is a hard edge, 1 falls off from the centre.
    pub falloff: f32,
    pub strength: f32,
}

/// One edit of a terrain document: plain data, undoable and serialisable.
#[derive(Clone, PartialEq, Debug)]
pub enum TerrainEdit {
    /// Sculpt, smooth, flatten, paint or cut holes in the source tiles.
    Stroke(BrushStroke),
    /// Adds a spline, or replaces the one with its id.
    PlaceSpline(SplineRoad),
    /// Removes the spline with this id.
    RemoveSpline { id: u32 },
    /// Adds hand placements of persistent foliage.
    PlaceFoliage(Vec<FoliagePlacement>),
    /// Removes the hand placements inside the rectangle and keeps scattered foliage out of it.
    EraseFoliage(ScatterExclusion),
    /// Erodes the source tiles over a rectangle (TERR-25).
    Erode(ErodeRegion),
}

impl TerrainEdit {
    /// A short name of the edit's kind: `stroke`, `place_spline`, `remove_spline`,
    /// `place_foliage`, `erase_foliage` or `erode`.
    pub fn kind(&self) -> &'static str {
        match self {
            TerrainEdit::Stroke(_) => "stroke",
            TerrainEdit::PlaceSpline(_) => "place_spline",
            TerrainEdit::RemoveSpline { .. } => "remove_spline",
            TerrainEdit::PlaceFoliage(_) => "place_foliage",
            TerrainEdit::EraseFoliage(_) => "erase_foliage",
            TerrainEdit::Erode(_) => "erode",
        }
    }
}

/// The persistent foliage a document cooks: the inputs of a [`FoliageScatter`].
#[derive(Clone, PartialEq, Debug)]
pub struct FoliageInputs {
    pub types: Vec<FoliageType>,
    pub rules: Vec<ScatterRule>,
    /// The world seed the rules' seeds are mixed with.
    pub seed: u64,
    pub placements: Vec<FoliagePlacement>,
    pub exclusions: Vec<ScatterExclusion>,
}

/// An edit's number in its document, from 1 and never reused.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EditId(pub u64);

/// What applying, undoing or redoing an edit did.
#[derive(Clone, PartialEq, Debug)]
pub struct EditReceipt {
    pub id: EditId,
    pub kind: &'static str,
    /// The cells whose source tile the edit changed, ascending.
    pub changed_cells: Vec<CellId>,
    /// How many cooked tiles and foliage lists are now stale, all edits counted.
    pub stale_tiles: usize,
    pub stale_foliage: usize,
}

/// What [`TerrainDocument::recook`] cooked.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct RecookReport {
    /// The cells whose tile was cooked again, ascending.
    pub tiles: Vec<CellId>,
    /// The cells whose foliage list was cooked again, ascending.
    pub foliage: Vec<CellId>,
}

/// How to put one source tile back as it was before a stroke or an erosion (TERR-26).
#[derive(Clone, Debug)]
enum TileUndo {
    /// The whole prior tile: its resolution or layer list changed, or the change covers most
    /// of it.
    Whole(SourceTile),
    Patch(TilePatch),
}

/// The prior values of the samples and quads an edit changed in one tile: a rectangle of
/// samples (heights and every layer's weights) and the hole flags it changed. Taken by
/// comparing the tile before and after, so no changed value is missed.
#[derive(Clone, Debug)]
struct TilePatch {
    cell: CellId,
    /// Samples `[i0, j0, i1, j1)`, empty when no height or weight changed.
    samples: [usize; 4],
    heights: Vec<f32>,
    /// Per layer, in the tile's order (unchanged by the edit), its weights in `samples`.
    weights: Vec<Vec<u8>>,
    holes: Holes,
}

/// The prior hole flags of a [`TilePatch`].
#[derive(Clone, Debug)]
enum Holes {
    /// The tile had none and has none.
    Same,
    /// Quads `[i0, j0, i1, j1)` and their prior flags.
    Rect([usize; 4], Vec<bool>),
    /// The whole prior list: the edit made or emptied it.
    All(Vec<bool>),
}

impl TileUndo {
    /// The undo of `after` replacing `before`.
    fn of(before: SourceTile, after: &SourceTile) -> TileUndo {
        let same_shape = before.resolution == after.resolution
            && before.layers.len() == after.layers.len()
            && before
                .layers
                .iter()
                .zip(&after.layers)
                .all(|(a, b)| a.id == b.id);
        if !same_shape {
            return TileUndo::Whole(before);
        }
        let n = usize::from(before.resolution);
        let samples = changed_rect(n, |k| {
            before.heights[k].to_bits() != after.heights[k].to_bits()
                || before
                    .layers
                    .iter()
                    .zip(&after.layers)
                    .any(|(a, b)| a.weights[k] != b.weights[k])
        });
        let q = n - 1;
        let holes = if before.holes.len() != after.holes.len() {
            // A first cut or a list emptied: the whole prior list, often empty.
            Holes::All(before.holes.clone())
        } else if before.holes.is_empty() {
            Holes::Same
        } else {
            let quads = changed_rect(q, |k| before.holes[k] != after.holes[k]);
            Holes::Rect(quads, rect_values(&before.holes, q, quads))
        };
        let area = |r: [usize; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        // A patch of most of the tile saves little; keep the tile.
        if area(samples) * 2 > n * n {
            return TileUndo::Whole(before);
        }
        TileUndo::Patch(TilePatch {
            cell: before.cell,
            samples,
            heights: rect_values(&before.heights, n, samples),
            weights: before
                .layers
                .iter()
                .map(|l| rect_values(&l.weights, n, samples))
                .collect(),
            holes,
        })
    }

    fn cell(&self) -> CellId {
        match self {
            TileUndo::Whole(tile) => tile.cell,
            TileUndo::Patch(patch) => patch.cell,
        }
    }

    /// Bytes of tile data it holds.
    fn bytes(&self) -> usize {
        match self {
            TileUndo::Whole(tile) => {
                tile.heights.len() * 4
                    + tile.layers.iter().map(|l| l.weights.len()).sum::<usize>()
                    + tile.holes.len()
            }
            TileUndo::Patch(p) => {
                let holes = match &p.holes {
                    Holes::Same => 0,
                    Holes::Rect(_, flags) | Holes::All(flags) => flags.len(),
                };
                p.heights.len() * 4 + p.weights.iter().map(Vec::len).sum::<usize>() + holes
            }
        }
    }

    /// Puts the prior values back into `sources`.
    fn restore(self, sources: &mut BTreeMap<CellId, SourceTile>) {
        match self {
            TileUndo::Whole(tile) => {
                sources.insert(tile.cell, tile);
            }
            TileUndo::Patch(p) => {
                let Some(tile) = sources.get_mut(&p.cell) else {
                    return;
                };
                let n = usize::from(tile.resolution);
                write_rect(&mut tile.heights, n, p.samples, &p.heights);
                for (layer, weights) in tile.layers.iter_mut().zip(&p.weights) {
                    write_rect(&mut layer.weights, n, p.samples, weights);
                }
                match p.holes {
                    Holes::Same => {}
                    Holes::Rect(quads, flags) => write_rect(&mut tile.holes, n - 1, quads, &flags),
                    Holes::All(flags) => tile.holes = flags,
                }
            }
        }
    }
}

/// The smallest rectangle `[i0, j0, i1, j1)` of an `n × n` row-major grid holding every
/// index where `changed` is true; `[0; 4]` when none is.
fn changed_rect(n: usize, changed: impl Fn(usize) -> bool) -> [usize; 4] {
    let mut r = [n, n, 0, 0];
    for j in 0..n {
        for i in 0..n {
            if changed(j * n + i) {
                r = [r[0].min(i), r[1].min(j), r[2].max(i + 1), r[3].max(j + 1)];
            }
        }
    }
    if r[2] == 0 {
        [0; 4]
    } else {
        r
    }
}

fn rect_values<T: Copy>(values: &[T], n: usize, r: [usize; 4]) -> Vec<T> {
    let mut out = Vec::with_capacity((r[2] - r[0]) * (r[3] - r[1]));
    for j in r[1]..r[3] {
        out.extend_from_slice(&values[j * n + r[0]..j * n + r[2]]);
    }
    out
}

fn write_rect<T: Copy>(values: &mut [T], n: usize, r: [usize; 4], from: &[T]) {
    let w = r[2] - r[0];
    for (row, j) in (r[1]..r[3]).enumerate() {
        values[j * n + r[0]..j * n + r[2]].copy_from_slice(&from[row * w..row * w + w]);
    }
}

/// How to put the document back as it was before an edit.
#[derive(Clone, Debug)]
enum Undo {
    /// The prior values of every tile the stroke or erosion changed (TERR-26).
    Tiles(Vec<TileUndo>),
    /// The spline that had the id before, if any.
    Spline { id: u32, prior: Option<SplineRoad> },
    /// How many placements the edit appended.
    Placed(usize),
    /// The placements the erase took out, with their indices, ascending.
    Erased(Vec<(usize, FoliagePlacement)>),
}

#[derive(Clone, Debug)]
struct Applied {
    id: EditId,
    edit: TerrainEdit,
    undo: Undo,
}

/// A world's authored terrain, edited by commands with undo and redo, and cooked by region.
#[derive(Clone, Debug)]
pub struct TerrainDocument {
    sources: SourceSet,
    layers: Vec<TerrainLayer>,
    splines: BTreeMap<u32, SplineRoad>,
    foliage: Option<FoliageInputs>,
    /// What shelters the ground, beside its meshes (TERR-43).
    canopies: Vec<ShelterCanopy>,
    shelter_states: Vec<ShelterState>,
    done: VecDeque<Applied>,
    undone: Vec<(EditId, TerrainEdit)>,
    stale_tiles: BTreeSet<CellId>,
    stale_foliage: BTreeSet<CellId>,
    next_id: u64,
    /// Each cell's meta as it was opened (TERR-20).
    source_meta: BTreeMap<CellId, SourceMeta>,
}

impl TerrainDocument {
    /// A document of `sources` (roads not applied), the world's `layers`, its `splines` and
    /// its persistent foliage, if any. Every cell starts stale. Refuses two splines with one
    /// id, a spline or foliage input that does not validate, and a layer table that does not.
    pub fn new(
        sources: SourceSet,
        layers: Vec<TerrainLayer>,
        splines: Vec<SplineRoad>,
        foliage: Option<FoliageInputs>,
    ) -> Result<TerrainDocument, TerrainCookError> {
        Terrain::new(*sources.grid())
            .set_layers(layers.clone())
            .map_err(|err| TerrainCookError::BadEdit(layer_reason(&err)))?;
        let mut map = BTreeMap::new();
        for spline in splines {
            RoadCurve::new(spline.clone())?;
            let id = spline.id;
            if map.insert(id, spline).is_some() {
                return Err(TerrainCookError::BadEdit("two splines have the same id"));
            }
        }
        let cells: BTreeSet<CellId> = sources.cells().collect();
        let mut doc = TerrainDocument {
            sources,
            layers,
            splines: map,
            foliage,
            canopies: Vec::new(),
            shelter_states: Vec::new(),
            done: VecDeque::new(),
            undone: Vec::new(),
            stale_tiles: cells.clone(),
            stale_foliage: BTreeSet::new(),
            next_id: 1,
            source_meta: BTreeMap::new(),
        };
        if doc.foliage.is_some() {
            doc.foliage_scatter()?;
            doc.stale_foliage = cells;
        }
        Ok(doc)
    }

    /// A document of the source tiles under `dir` ([`read_source_dir`]), as
    /// [`TerrainDocument::new`] makes one, keeping each cell's meta for [`TerrainDocument::save`].
    pub fn open(
        dir: &Path,
        grid: GridDesc,
        layers: Vec<TerrainLayer>,
        splines: Vec<SplineRoad>,
        foliage: Option<FoliageInputs>,
    ) -> Result<TerrainDocument, TerrainCookError> {
        let (sources, meta) = read_source_dir(dir, grid)?;
        let mut doc = TerrainDocument::new(sources, layers, splines, foliage)?;
        doc.source_meta = meta;
        Ok(doc)
    }

    /// Writes the sources under `dir` ([`write_source_dir`]), leaving the files whose bytes are
    /// unchanged alone. Each cell keeps its procgen source; its stroke hash becomes
    /// [`TerrainDocument::stroke_hash`] when the history has edits, and stays as opened when it
    /// has none. The history is kept: saving is not an edit.
    ///
    /// `dir` is trusted as a root; a save under a game's content folder is
    /// [`TerrainDocument::save_in_content`].
    pub fn save(&self, dir: &Path) -> Result<SaveReport, TerrainCookError> {
        write_source_dir(dir, &self.sources, &self.save_meta())
    }

    /// [`TerrainDocument::save`] under the game's content folder `content_root`, through
    /// [`write_source_dir_in_content`]: a `dir` that leads out of the content folder, through a
    /// linked parent or `..`, is refused with nothing written (TERR-28).
    pub fn save_in_content(
        &self,
        content_root: &Path,
        dir: &Path,
    ) -> Result<SaveReport, TerrainCookError> {
        write_source_dir_in_content(content_root, dir, &self.sources, &self.save_meta())
    }

    /// Each cell's meta as a save writes it.
    fn save_meta(&self) -> BTreeMap<CellId, SourceMeta> {
        let hash = self.stroke_hash();
        self.sources
            .cells()
            .map(|cell| {
                let mut meta = self.source_meta.get(&cell).cloned().unwrap_or_default();
                if hash.is_some() {
                    meta.last_stroke_hash.clone_from(&hash);
                }
                (cell, meta)
            })
            .collect()
    }

    /// The meta a cell's files were opened with, if the document was opened from files.
    pub fn source_meta(&self, cell: CellId) -> Option<&SourceMeta> {
        self.source_meta.get(&cell)
    }

    /// The BLAKE3 hash, as 64 lowercase hex digits, of the `MTED` edit log of the history
    /// ([`encode_edits`](crate::encode_edits)), or `None` when the history is empty. Two
    /// documents with the same history give the same hash.
    pub fn stroke_hash(&self) -> Option<String> {
        if self.done.is_empty() {
            return None;
        }
        let log = encode_edits(self.done.iter().map(|applied| &applied.edit));
        Some(blake3::hash(&log).to_hex().to_string())
    }

    pub fn grid(&self) -> &GridDesc {
        self.sources.grid()
    }

    /// The authored source tiles, roads not applied.
    pub fn sources(&self) -> &SourceSet {
        &self.sources
    }

    pub fn layers(&self) -> &[TerrainLayer] {
        &self.layers
    }

    /// The splines, ascending by id.
    pub fn splines(&self) -> impl ExactSizeIterator<Item = &SplineRoad> + '_ {
        self.splines.values()
    }

    pub fn foliage(&self) -> Option<&FoliageInputs> {
        self.foliage.as_ref()
    }

    /// Bytes of source tile data the undo history holds: whole prior tiles, or the prior values
    /// of the rectangles strokes and erosions changed (TERR-26).
    pub fn undo_bytes(&self) -> usize {
        self.done
            .iter()
            .map(|a| match &a.undo {
                Undo::Tiles(tiles) => tiles.iter().map(TileUndo::bytes).sum(),
                _ => 0,
            })
            .sum()
    }

    /// The edits that can be undone, oldest first.
    pub fn history(&self) -> impl ExactSizeIterator<Item = (EditId, &TerrainEdit)> + '_ {
        self.done.iter().map(|applied| (applied.id, &applied.edit))
    }

    /// The edits that can be redone, the next one first.
    pub fn redo_list(&self) -> impl ExactSizeIterator<Item = (EditId, &TerrainEdit)> + '_ {
        self.undone.iter().rev().map(|(id, edit)| (*id, edit))
    }

    /// The cells whose cooked tile is out of date, ascending.
    pub fn stale_tiles(&self) -> &BTreeSet<CellId> {
        &self.stale_tiles
    }

    /// The cells whose cooked foliage list is out of date, ascending.
    pub fn stale_foliage(&self) -> &BTreeSet<CellId> {
        &self.stale_foliage
    }

    /// Marks every tile and foliage list stale, so the next [`TerrainDocument::recook`] cooks
    /// the whole world.
    pub fn mark_all_stale(&mut self) {
        self.stale_tiles = self.sources.cells().collect();
        if self.foliage.is_some() {
            self.stale_foliage = self.stale_tiles.clone();
        }
    }

    /// Applies an edit and makes it the newest in the history; the redo list is cleared.
    /// Nothing changes when the edit is refused.
    pub fn apply(&mut self, edit: TerrainEdit) -> Result<EditReceipt, TerrainCookError> {
        let id = EditId(self.next_id);
        let receipt = self.apply_as(id, edit)?;
        self.next_id += 1;
        self.undone.clear();
        Ok(receipt)
    }

    /// Undoes the newest edit, putting back exactly what it changed. `None` with nothing to
    /// undo.
    pub fn undo(&mut self) -> Option<EditReceipt> {
        let applied = self.done.pop_back()?;
        let kind = applied.edit.kind();
        let mut changed = Vec::new();
        match applied.undo {
            Undo::Tiles(prior) => {
                for tile in prior {
                    changed.push(tile.cell());
                    tile.restore(&mut self.sources.tiles);
                }
                self.mark_tiles(&changed);
            }
            Undo::Spline { id, prior } => {
                let now = match prior {
                    Some(spline) => self.splines.insert(id, spline),
                    None => self.splines.remove(&id),
                };
                if let Some(now) = now {
                    self.mark_spline(&now);
                }
                if let Some(back) = self.splines.get(&id).cloned() {
                    self.mark_spline(&back);
                }
            }
            Undo::Placed(count) => {
                if let Some(foliage) = &mut self.foliage {
                    let keep = foliage.placements.len() - count;
                    let gone: Vec<FoliagePlacement> = foliage.placements.drain(keep..).collect();
                    self.mark_placements(&gone);
                }
            }
            Undo::Erased(removed) => {
                if let Some(foliage) = &mut self.foliage {
                    let zone = foliage.exclusions.pop();
                    for (at, placement) in &removed {
                        foliage.placements.insert(*at, *placement);
                    }
                    if let Some(zone) = zone {
                        self.mark_rect(zone.min, zone.max, true);
                    }
                }
            }
        }
        self.undone.push((applied.id, applied.edit));
        changed.sort();
        Some(self.receipt(applied.id, kind, changed))
    }

    /// Applies again the edit undone last. `Ok(None)` with nothing to redo.
    pub fn redo(&mut self) -> Result<Option<EditReceipt>, TerrainCookError> {
        let Some((id, edit)) = self.undone.pop() else {
            return Ok(None);
        };
        match self.apply_as(id, edit.clone()) {
            Ok(receipt) => Ok(Some(receipt)),
            Err(err) => {
                self.undone.push((id, edit));
                Err(err)
            }
        }
    }

    fn apply_as(&mut self, id: EditId, edit: TerrainEdit) -> Result<EditReceipt, TerrainCookError> {
        let kind = edit.kind();
        let (undo, changed) = match &edit {
            TerrainEdit::Stroke(_) | TerrainEdit::Erode(_) => {
                let tiles = match &edit {
                    TerrainEdit::Stroke(stroke) => self.stroke(stroke)?,
                    TerrainEdit::Erode(region) => self.erode_region(region)?,
                    _ => unreachable!(),
                };
                let mut prior = Vec::with_capacity(tiles.len());
                let mut changed = Vec::with_capacity(tiles.len());
                for tile in tiles {
                    changed.push(tile.cell);
                    let cell = tile.cell;
                    if let Some(old) = self.sources.tiles.insert(cell, tile) {
                        prior.push(TileUndo::of(old, &self.sources.tiles[&cell]));
                    }
                }
                self.mark_tiles(&changed);
                (Undo::Tiles(prior), changed)
            }
            TerrainEdit::PlaceSpline(spline) => {
                RoadCurve::new(spline.clone())?;
                self.check_layer(spline.surface_layer)?;
                if let Some(shoulder) = spline.shoulder_layer {
                    self.check_layer(shoulder)?;
                }
                let prior = self.splines.insert(spline.id, spline.clone());
                if let Some(prior) = &prior {
                    self.mark_spline(prior);
                }
                self.mark_spline(spline);
                (
                    Undo::Spline {
                        id: spline.id,
                        prior,
                    },
                    Vec::new(),
                )
            }
            TerrainEdit::RemoveSpline { id } => {
                let prior = self
                    .splines
                    .remove(id)
                    .ok_or(TerrainCookError::BadEdit("no spline has that id"))?;
                self.mark_spline(&prior);
                (
                    Undo::Spline {
                        id: *id,
                        prior: Some(prior),
                    },
                    Vec::new(),
                )
            }
            TerrainEdit::PlaceFoliage(placements) => {
                let foliage = self.foliage.as_ref().ok_or(TerrainCookError::BadEdit(
                    "the document has no persistent foliage",
                ))?;
                if placements.is_empty() || placements.len() > MAX_EDIT_PLACEMENTS {
                    return Err(TerrainCookError::BadEdit(
                        "an edit places 1 to 4,096 instances",
                    ));
                }
                check_placements(foliage, placements)?;
                if let Some(foliage) = &mut self.foliage {
                    foliage.placements.extend_from_slice(placements);
                }
                self.mark_placements(placements);
                (Undo::Placed(placements.len()), Vec::new())
            }
            TerrainEdit::EraseFoliage(zone) => {
                let ok = zone.min.iter().chain(&zone.max).all(|v| v.is_finite())
                    && zone.min[0] <= zone.max[0]
                    && zone.min[1] <= zone.max[1];
                if !ok {
                    return Err(TerrainCookError::BadEdit(
                        "an erase needs finite corners with min not past max",
                    ));
                }
                let foliage = self.foliage.as_mut().ok_or(TerrainCookError::BadEdit(
                    "the document has no persistent foliage",
                ))?;
                let inside = |p: &FoliagePlacement| {
                    let (x, z) = (p.position.0.x, p.position.0.z);
                    x >= zone.min[0] && x <= zone.max[0] && z >= zone.min[1] && z <= zone.max[1]
                };
                let mut removed = Vec::new();
                let mut kept = Vec::with_capacity(foliage.placements.len());
                for (at, placement) in foliage.placements.iter().enumerate() {
                    if inside(placement) {
                        removed.push((at, *placement));
                    } else {
                        kept.push(*placement);
                    }
                }
                foliage.placements = kept;
                foliage.exclusions.push(*zone);
                self.mark_rect(zone.min, zone.max, true);
                (Undo::Erased(removed), Vec::new())
            }
        };
        self.done.push_back(Applied { id, edit, undo });
        if self.done.len() > MAX_UNDO {
            self.done.pop_front();
        }
        Ok(self.receipt(id, kind, changed))
    }

    fn receipt(&self, id: EditId, kind: &'static str, changed_cells: Vec<CellId>) -> EditReceipt {
        EditReceipt {
            id,
            kind,
            changed_cells,
            stale_tiles: self.stale_tiles.len(),
            stale_foliage: self.stale_foliage.len(),
        }
    }

    fn check_layer(&self, layer: TerrainLayerId) -> Result<(), TerrainCookError> {
        if self.layers.iter().any(|l| l.id == layer) {
            Ok(())
        } else {
            Err(TerrainCookError::BadEdit(
                "the layer is not in the world's layer table",
            ))
        }
    }

    /// The source tiles a stroke changes, as they are after it. Refuses a stroke that does
    /// not validate, or that paints a ninth layer into a tile.
    fn stroke(&self, stroke: &BrushStroke) -> Result<Vec<SourceTile>, TerrainCookError> {
        let bad = TerrainCookError::BadEdit;
        let n = stroke.samples.len();
        if n == 0 || n > MAX_STROKE_SAMPLES {
            return Err(bad("a stroke has 1 to 4,096 samples"));
        }
        if !(stroke.radius_m > 0.0 && stroke.radius_m <= MAX_BRUSH_RADIUS_M) {
            return Err(bad("the brush radius is not above 0 and at most 512 m"));
        }
        if !(0.0..=1.0).contains(&stroke.falloff) {
            return Err(bad("the falloff is not 0 to 1"));
        }
        let max_strength = match stroke.op {
            BrushOp::Raise | BrushOp::Lower => MAX_RAISE_PER_DAB_M,
            _ => 1.0,
        };
        if !(stroke.strength >= 0.0 && stroke.strength <= max_strength) {
            return Err(bad(
                "the strength is not 0 to 64 m (raise, lower) or 0 to 1 (others)",
            ));
        }
        if stroke
            .samples
            .iter()
            .any(|s| !(s.x.is_finite() && s.z.is_finite() && (0.0..=1.0).contains(&s.pressure)))
        {
            return Err(bad("a sample is not finite or its pressure is not 0 to 1"));
        }
        match stroke.op {
            BrushOp::Flatten { height_m }
                if !(height_m.is_finite() && height_m.abs() <= MAX_SOURCE_HEIGHT_M) =>
            {
                return Err(bad("the flatten height is not a height the cook accepts"));
            }
            BrushOp::Paint { layer } => self.check_layer(layer)?,
            _ => {}
        }
        let grid = *self.sources.grid();
        let radius = f64::from(stroke.radius_m);
        let inner = radius * (1.0 - f64::from(stroke.falloff));
        if let BrushOp::Erode(erosion) = stroke.op {
            return self.erode_stroke(stroke, erosion, radius, inner);
        }
        // TERR-37: raise, lower, flatten and paint change a sample from that sample alone, so
        // each tile takes all its dabs in one pass; smoothing and holes go a dab at a time.
        let one_pass = !matches!(stroke.op, BrushOp::Smooth | BrushOp::Hole { .. });
        let mut work: BTreeMap<CellId, (SourceTile, Vec<Dab>)> = BTreeMap::new();
        for dab in &stroke.samples {
            let reach = DAabb {
                min: WorldPos(DVec3::new(dab.x - radius, -1.0, dab.z - radius)),
                max: WorldPos(DVec3::new(dab.x + radius, 1.0, dab.z + radius)),
            };
            let amount = f64::from(stroke.strength) * f64::from(dab.pressure);
            for cell in grid.cell_range(0, reach) {
                let Some(source) = self.sources.tiles.get(&cell) else {
                    continue;
                };
                let (tile, dabs) = work
                    .entry(cell)
                    .or_insert_with(|| (source.clone(), Vec::new()));
                let min = cell.bounds(&grid).min.0;
                let brush = Dab {
                    x: dab.x - min.x,
                    z: dab.z - min.z,
                    radius,
                    inner,
                    amount,
                    spacing: grid.leaf_size_m / f64::from(tile.resolution - 1),
                };
                if one_pass {
                    dabs.push(brush);
                } else {
                    dab_tile(tile, stroke.op, &brush);
                }
            }
        }
        let work = work
            .into_iter()
            .map(|(cell, (mut tile, dabs))| {
                stroke_tile(&mut tile, stroke.op, &dabs);
                (cell, tile)
            })
            .collect();
        self.changed_tiles(work)
    }

    /// A stroke's erosion: once over its footprint, each lattice point weighed by the
    /// strongest dab there.
    fn erode_stroke(
        &self,
        stroke: &BrushStroke,
        erosion: Erosion,
        radius: f64,
        inner: f64,
    ) -> Result<Vec<SourceTile>, TerrainCookError> {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for s in &stroke.samples {
            min = [min[0].min(s.x - radius), min[1].min(s.z - radius)];
            max = [max[0].max(s.x + radius), max[1].max(s.z + radius)];
        }
        let strength = f64::from(stroke.strength);
        let mut weigh = |area: &crate::erosion::Area, weight: &mut [f64]| {
            for s in &stroke.samples {
                let amount = strength * f64::from(s.pressure);
                if amount <= 0.0 {
                    continue;
                }
                let dab = Dab {
                    x: s.x,
                    z: s.z,
                    radius,
                    inner,
                    amount,
                    spacing: 1.0,
                };
                let (Some((i0, i1)), Some((j0, j1))) = (
                    area.span(0, s.x - radius, s.x + radius),
                    area.span(1, s.z - radius, s.z + radius),
                ) else {
                    continue;
                };
                for j in j0..=j1 {
                    for i in i0..=i1 {
                        let [x, z] = area.world(i, j);
                        let w = (dab.weight(x, z) * amount).min(1.0);
                        let slot = &mut weight[j * area.nx + i];
                        if w > *slot {
                            *slot = w;
                        }
                    }
                }
            }
        };
        let work = erode_sources(&self.sources, min, max, erosion, &mut weigh)?;
        self.changed_tiles(work)
    }

    /// A region erosion's changed tiles.
    fn erode_region(&self, region: &ErodeRegion) -> Result<Vec<SourceTile>, TerrainCookError> {
        if !(0.0..=1.0).contains(&region.strength) {
            return Err(TerrainCookError::BadEdit("the strength is not 0 to 1"));
        }
        let strength = f64::from(region.strength);
        let work = erode_sources(
            &self.sources,
            region.min,
            region.max,
            region.erosion,
            &mut |_, weight: &mut [f64]| weight.fill(strength),
        )?;
        self.changed_tiles(work)
    }

    /// The tiles of `work` that differ from the sources, refusing a ninth layer in any.
    fn changed_tiles(
        &self,
        work: BTreeMap<CellId, SourceTile>,
    ) -> Result<Vec<SourceTile>, TerrainCookError> {
        let mut out = Vec::new();
        for (cell, tile) in work {
            if self.sources.tiles.get(&cell) == Some(&tile) {
                continue;
            }
            let used = tile
                .layers
                .iter()
                .filter(|l| l.weights.iter().any(|w| *w != 0))
                .count();
            if used > MAX_TILE_LAYERS {
                return Err(TerrainCookError::TooManyLayers { cell, count: used });
            }
            out.push(tile);
        }
        Ok(out)
    }

    /// Marks stale the tiles of `changed` cells and the cells within two of them (a tile's
    /// cook reads its neighbours' edges and height steps), and their foliage.
    fn mark_tiles(&mut self, changed: &[CellId]) {
        for cell in changed {
            let b = cell.bounds(self.sources.grid());
            self.mark_rect([b.min.0.x, b.min.0.z], [b.max.0.x, b.max.0.z], false);
        }
    }

    /// Marks stale the tiles near a spline and the foliage its distance curves reach.
    fn mark_spline(&mut self, spline: &SplineRoad) {
        let Ok(curve) = RoadCurve::new(spline.clone()) else {
            return;
        };
        let b = curve.bounds();
        let grow = 2.0;
        let min = [b.min.0.x - grow, b.min.0.z - grow];
        let max = [b.max.0.x + grow, b.max.0.z + grow];
        // Every spline paints, and roads also move the ground.
        self.mark_rect(min, max, false);
        let reach = self.spline_reach_m();
        self.mark_foliage(
            [min[0] - reach, min[1] - reach],
            [max[0] + reach, max[1] + reach],
        );
    }

    fn mark_placements(&mut self, placements: &[FoliagePlacement]) {
        for p in placements {
            let (x, z) = (p.position.0.x, p.position.0.z);
            self.mark_rect([x, z], [x, z], true);
        }
    }

    /// Marks stale what a change inside the rectangle reaches: with `foliage_only`, the
    /// foliage of the cells within the scatter's reach; otherwise also the tiles of the cells
    /// within two cells, and the foliage within the scatter's reach of those.
    fn mark_rect(&mut self, min: [f64; 2], max: [f64; 2], foliage_only: bool) {
        let grid = *self.sources.grid();
        if !foliage_only {
            let leaf = grid.leaf_size_m * 2.0;
            for cell in grid.cell_range(0, flat_box(min, max, leaf)) {
                if self.sources.tiles.contains_key(&cell) {
                    self.stale_tiles.insert(cell);
                }
            }
            self.mark_foliage(
                [min[0] - leaf, min[1] - leaf],
                [max[0] + leaf, max[1] + leaf],
            );
        } else {
            self.mark_foliage(min, max);
        }
    }

    fn mark_foliage(&mut self, min: [f64; 2], max: [f64; 2]) {
        let Some(reach) = self.scatter_reach_m() else {
            return;
        };
        let grid = *self.sources.grid();
        for cell in grid.cell_range(0, flat_box(min, max, reach)) {
            if self.sources.tiles.contains_key(&cell) {
                self.stale_foliage.insert(cell);
            }
        }
    }

    /// How far a change can move a cooked instance: the thinning's reach of the widest type.
    fn scatter_reach_m(&self) -> Option<f64> {
        let foliage = self.foliage.as_ref()?;
        let spacing = foliage
            .types
            .iter()
            .map(|t| f64::from(t.min_spacing_m))
            .fold(0.0, f64::max);
        Some(f64::from(2 * crate::SCATTER_ROUNDS + 1) * spacing)
    }

    /// How far from a spline a rule's spline-distance curve still changes.
    fn spline_reach_m(&self) -> f64 {
        self.foliage.as_ref().map_or(0.0, |foliage| {
            foliage
                .rules
                .iter()
                .filter_map(|rule| rule.spline_distance.as_ref())
                .filter_map(|(_, curve)| curve.points().last())
                .map(|point| f64::from(point[0]).max(0.0))
                .fold(0.0, f64::max)
        })
    }

    /// The splines as road curves, ascending by id.
    pub fn road_curves(&self) -> Result<Vec<RoadCurve>, TerrainCookError> {
        self.splines.values().cloned().map(RoadCurve::new).collect()
    }

    /// Sets the crowns of the document's foliage types and what each data layer's state takes away,
    /// for the shelter masks (TERR-43). Not an edit: it changes no tile and no foliage list, and undo
    /// leaves it. Refuses a crown of no foliage type or with a size that is not one, two of one
    /// type, and two states of one layer.
    pub fn set_shelter(
        &mut self,
        canopies: Vec<ShelterCanopy>,
        states: Vec<ShelterState>,
    ) -> Result<(), TerrainCookError> {
        // What a state hides is checked against the world's meshes, which the document has not.
        let mut layers = BTreeSet::new();
        if let Some(twice) = states.iter().find(|state| !layers.insert(state.layer)) {
            let name = twice.layer.0;
            let reason = format!("two states for data layer {name}");
            return Err(TerrainCookError::Shelter(reason));
        }
        let inputs = ShelterInputs::of_world(&canopies, &[], []);
        let types = self.foliage.as_ref().map_or(0, |f| f.types.len());
        ShelterPlan::new(*self.sources.grid(), &inputs, types)?;
        self.canopies = canopies;
        self.shelter_states = states;
        Ok(())
    }

    pub fn canopies(&self) -> &[ShelterCanopy] {
        &self.canopies
    }

    pub fn shelter_states(&self) -> &[ShelterState] {
        &self.shelter_states
    }

    /// The inputs of the shelter masks for [`TerrainCooker::with_shelter`]: the document's crowns and
    /// states, and the world's meshes, each base content or of a data layer.
    pub fn shelter_inputs(
        &self,
        meshes: impl IntoIterator<Item = (Option<DataLayerId>, ShelterMesh)>,
    ) -> ShelterInputs {
        ShelterInputs::of_world(&self.canopies, &self.shelter_states, meshes)
    }

    /// The foliage cook of the document's inputs and splines, or `None` without foliage.
    pub fn foliage_scatter(&self) -> Result<Option<FoliageScatter>, TerrainCookError> {
        let Some(foliage) = &self.foliage else {
            return Ok(None);
        };
        let scatter = FoliageScatter::new(
            *self.sources.grid(),
            foliage.types.clone(),
            foliage.rules.clone(),
            foliage.seed,
        )?
        .with_roads(&self.road_curves()?)
        .with_exclusions(foliage.exclusions.clone())
        .with_placements(foliage.placements.clone())?;
        Ok(Some(scatter))
    }

    /// Cooks the tiles of `cells` with the roads applied: the same bytes as
    /// [`TerrainDocument::cook_all_tiles`] gives those cells, from the sources within two
    /// cells of each.
    pub fn cook_tiles(&self, cells: &[CellId]) -> Result<Vec<HeightfieldTile>, TerrainCookError> {
        let grid = *self.sources.grid();
        let mut near = BTreeMap::new();
        for cell in cells {
            if !self.sources.tiles.contains_key(cell) {
                return Err(TerrainCookError::NoSource(*cell));
            }
            let (cx, cy) = (i64::from(cell.x()), i64::from(cell.y()));
            for y in cy - 2..=cy + 2 {
                for x in cx - 2..=cx + 2 {
                    let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                        continue;
                    };
                    let Some(at) = CellId::new(0, x, y, 0) else {
                        continue;
                    };
                    if let Some(tile) = self.sources.tiles.get(&at) {
                        near.entry(at).or_insert_with(|| tile.clone());
                    }
                }
            }
        }
        let mut region = SourceSet { grid, tiles: near };
        region.apply_roads(&self.road_curves()?);
        cells.iter().map(|cell| region.cook(*cell)).collect()
    }

    /// Cooks every tile with the roads applied, ascending by cell.
    pub fn cook_all_tiles(&self) -> Result<Vec<HeightfieldTile>, TerrainCookError> {
        let mut all = self.sources.clone();
        all.apply_roads(&self.road_curves()?);
        all.cook_all()
    }

    /// Cooks the stale tiles into `terrain` (giving it the document's layer table), then the
    /// stale foliage lists into `foliage` from it, and clears what it cooked. `terrain` must
    /// hold every other tile of the document for the foliage to be the whole world's.
    pub fn recook(
        &mut self,
        terrain: &mut Terrain,
        foliage: &mut FoliageInstances,
    ) -> Result<RecookReport, TerrainCookError> {
        if terrain.layers() != self.layers.as_slice() {
            terrain
                .set_layers(self.layers.clone())
                .map_err(|err| TerrainCookError::BadEdit(layer_reason(&err)))?;
        }
        let cells: Vec<CellId> = self.stale_tiles.iter().copied().collect();
        for tile in self.cook_tiles(&cells)? {
            let cell = tile.cell();
            terrain
                .insert_tile(tile)
                .map_err(|source| TerrainCookError::Tile { cell, source })?;
        }
        self.stale_tiles.clear();
        let mut cooked = Vec::new();
        if let Some(scatter) = self.foliage_scatter()? {
            for cell in &self.stale_foliage {
                if terrain.tile(*cell).is_some() {
                    foliage.insert(scatter.cook_cell(terrain, *cell)?);
                    cooked.push(*cell);
                }
            }
        }
        self.stale_foliage.clear();
        Ok(RecookReport {
            tiles: cells,
            foliage: cooked,
        })
    }

    /// A cooker of the document's sources, splines and foliage through `runner` (TERR-23).
    pub fn cooker<'a>(
        &'a self,
        runner: &'a StepRunner,
    ) -> Result<TerrainCooker<'a>, TerrainCookError> {
        let splines: Vec<SplineRoad> = self.splines.values().cloned().collect();
        TerrainCooker::new(&self.sources, &splines, self.foliage.as_ref(), runner)
    }

    /// [`TerrainDocument::recook`] through the derived-data cache: cooks the stale tiles and
    /// foliage lists as cached steps ([`TerrainCooker::cook`] of the stale region), puts them
    /// into `terrain` and `foliage`, and clears what it cooked. A payload whose inputs are in
    /// the cache is read from it; the bytes are the ones `recook` gives.
    pub fn recook_cached(
        &mut self,
        runner: &StepRunner,
        terrain: &mut Terrain,
        foliage: &mut FoliageInstances,
    ) -> Result<TerrainCook, TerrainCookError> {
        if terrain.layers() != self.layers.as_slice() {
            terrain
                .set_layers(self.layers.clone())
                .map_err(|err| TerrainCookError::BadEdit(layer_reason(&err)))?;
        }
        let region: Vec<CellId> = self
            .stale_tiles
            .union(&self.stale_foliage)
            .copied()
            .collect();
        if region.is_empty() {
            return Ok(TerrainCook::default());
        }
        let cook = self.cooker(runner)?.cook(Some(&region))?;
        for (cell, bytes) in &cook.tiles {
            if self.stale_tiles.contains(cell) {
                let tile =
                    HeightfieldTile::decode(bytes).map_err(|source| TerrainCookError::Tile {
                        cell: *cell,
                        source,
                    })?;
                terrain
                    .insert_tile(tile)
                    .map_err(|source| TerrainCookError::Tile {
                        cell: *cell,
                        source,
                    })?;
            }
        }
        for (cell, bytes) in &cook.foliage {
            if self.stale_foliage.contains(cell) {
                let data = FoliageCellData::decode(bytes).map_err(TerrainCookError::Foliage)?;
                foliage.insert(data);
            }
        }
        self.stale_tiles.clear();
        self.stale_foliage.clear();
        Ok(cook)
    }
}

fn layer_reason(err: &euc_terrain::TerrainError) -> &'static str {
    match err {
        euc_terrain::TerrainError::BadLayer(reason) => reason,
        _ => "the layer table is not valid",
    }
}

fn check_placements(
    foliage: &FoliageInputs,
    placements: &[FoliagePlacement],
) -> Result<(), TerrainCookError> {
    let bad = TerrainCookError::BadEdit;
    for p in placements {
        if usize::from(p.type_index) >= foliage.types.len() {
            return Err(bad("a placement names a type that is not in the table"));
        }
        let (pos, r) = (p.position.0, p.rotation);
        if !(pos.x.is_finite() && pos.y.is_finite() && pos.z.is_finite())
            || !(r.x.is_finite() && r.y.is_finite() && r.z.is_finite() && r.w.is_finite())
        {
            return Err(bad("a placement's position or rotation is not finite"));
        }
        if !(MIN_FOLIAGE_SCALE..=MAX_FOLIAGE_SCALE).contains(&p.scale) {
            return Err(bad("a placement's scale is outside 1/16 to 16"));
        }
    }
    Ok(())
}

/// A box on the ground plane, grown by `grow` metres, through the whole height.
fn flat_box(min: [f64; 2], max: [f64; 2], grow: f64) -> DAabb {
    DAabb {
        min: WorldPos(DVec3::new(min[0] - grow, -1.0, min[1] - grow)),
        max: WorldPos(DVec3::new(max[0] + grow, 1.0, max[1] + grow)),
    }
}

/// One dab in a tile's local metres.
#[cfg_attr(test, derive(Debug))]
struct Dab {
    x: f64,
    z: f64,
    radius: f64,
    inner: f64,
    amount: f64,
    spacing: f64,
}

impl Dab {
    /// The weight at `(x, z)` local metres, 0 outside the brush.
    fn weight(&self, x: f64, z: f64) -> f64 {
        let (dx, dz) = (x - self.x, z - self.z);
        let d2 = dx * dx + dz * dz;
        if d2 > self.radius * self.radius {
            return 0.0;
        }
        let d = d2.sqrt();
        if d <= self.inner {
            return 1.0;
        }
        let t = (self.radius - d) / (self.radius - self.inner);
        t * t * (3.0 - 2.0 * t)
    }

    /// The samples (or quads, with `quads`) along one axis the brush can reach.
    fn span(&self, centre: f64, last: usize, quads: bool) -> (usize, usize) {
        let shift = if quads { 0.5 } else { 0.0 };
        let lo = ((centre - self.radius) / self.spacing - shift).ceil();
        let hi = ((centre + self.radius) / self.spacing - shift).floor();
        let clamp = |v: f64| v.clamp(0.0, last as f64) as usize;
        (clamp(lo), clamp(hi))
    }

    /// The squared distance from the centre to `(x, z)`, as [`Self::weight`] computes it.
    fn d2(&self, x: f64, z: f64) -> f64 {
        let (dx, dz) = (x - self.x, z - self.z);
        dx * dx + dz * dz
    }

    /// The falloff weight at squared distance `d2`, for a point inside the brush and outside
    /// its inner radius: [`Self::weight`]'s smoothstep, the same operations in the same order.
    fn falloff(&self, d2: f64) -> f64 {
        let d = d2.sqrt();
        let t = (self.radius - d) / (self.radius - self.inner);
        t * t * (3.0 - 2.0 * t)
    }

    /// Appends the falloff weights of samples `start..end` of the row at local `z`
    /// (TERR-37): [`Self::falloff`] of each, at the same `x` and `dz` as [`Self::weight`]
    /// takes, in a loop the compiler runs several samples at a time.
    fn falloff_row(&self, start: usize, end: usize, z: f64, out: &mut Vec<f64>) {
        let dz = z - self.z;
        let dz2 = dz * dz;
        let from = out.len();
        out.resize(from + (end - start), 0.0);
        // A tile's resolution is a `u16`, so the index fits an `i32`, whose conversion to
        // `f64` is exact, as `usize`'s is, and runs several at a time.
        let first = start as i32;
        for (k, w) in out[from..].iter_mut().enumerate() {
            let i = f64::from(first + k as i32);
            let dx = i * self.spacing - self.x;
            *w = self.falloff(dx * dx + dz2);
        }
    }

    /// Row `j` of samples `lo..=hi` at local `z` (TERR-37): the samples inside the brush,
    /// where [`Self::weight`] is not 0 by distance, and within them those inside the inner
    /// radius, where it is exactly 1. Both are decided by the very comparisons `weight`
    /// makes, so a sample outside the first is one `weight` gives 0 and a sample inside the
    /// second one it gives 1; only the band between needs the smoothstep. `None` when the
    /// brush misses the row.
    fn row(&self, z: f64, lo: usize, hi: usize) -> Option<RowSpan> {
        let x = |i: usize| i as f64 * self.spacing;
        let r2 = self.radius * self.radius;
        let inside = |i: usize| self.d2(x(i), z) <= r2;
        let centre = self.x / self.spacing;
        let dz = z - self.z;
        let half = ((r2 - dz * dz).max(0.0)).sqrt() / self.spacing;
        let outer = sublevel(lo, hi, centre, half, inside)?;
        let inner_half = ((self.inner * self.inner - dz * dz).max(0.0)).sqrt() / self.spacing;
        let core = |i: usize| {
            let d2 = self.d2(x(i), z);
            d2 <= r2 && d2.sqrt() <= self.inner
        };
        let inner = sublevel(outer.0, outer.1, centre, inner_half, core);
        Some(RowSpan { outer, inner })
    }
}

/// One row of a dab's footprint: the samples `outer` (inclusive) the brush reaches, and the
/// samples `inner` among them it weighs 1, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowSpan {
    outer: (usize, usize),
    inner: Option<(usize, usize)>,
}

impl RowSpan {
    /// The row's samples in order as three ranges `start..end`, each marked `true` where the
    /// weight is 1: the band left of the core, the core, the band right of it. A range may be
    /// empty.
    fn parts(&self) -> [(usize, usize, bool); 3] {
        let (a, b) = self.outer;
        match self.inner {
            Some((c, d)) => [(a, c, false), (c, d + 1, true), (d + 1, b + 1, false)],
            None => [
                (a, b + 1, false),
                (b + 1, b + 1, true),
                (b + 1, b + 1, false),
            ],
        }
    }
}

/// The indices of `lo..=hi` where `test` holds, when they are one run around `centre` (an
/// index, not clamped) of about `half` either side: as a test of distance from a point is,
/// since the distance falls then rises along a row. `None` when it holds nowhere. `test` is
/// tried near the estimate only, so finding the run costs a few tests, not one a sample.
fn sublevel(
    lo: usize,
    hi: usize,
    centre: f64,
    half: f64,
    test: impl Fn(usize) -> bool,
) -> Option<(usize, usize)> {
    if lo > hi {
        return None;
    }
    let clamp = |v: f64| {
        if v.is_nan() {
            lo
        } else {
            v.clamp(lo as f64, hi as f64) as usize
        }
    };
    // The nearest index to the centre is where the distance is least, give or take a rounding
    // either side.
    let m = clamp(centre.round());
    let seed = [m, m.saturating_sub(1).max(lo), (m + 1).min(hi)]
        .into_iter()
        .find(|i| test(*i))?;
    let mut a = clamp((centre - half).ceil()).min(seed);
    if test(a) {
        while a > lo && test(a - 1) {
            a -= 1;
        }
    } else {
        while !test(a) {
            a += 1;
        }
    }
    let mut b = clamp((centre + half).floor()).max(seed);
    if test(b) {
        while b < hi && test(b + 1) {
            b += 1;
        }
    } else {
        while !test(b) {
            b -= 1;
        }
    }
    Some((a, b))
}

/// Sets each height to `change(height, weight)` where its weight is above 0 (TERR-37): one
/// loop for each op, which the compiler runs several samples at a time.
#[inline(always)]
fn brush_heights(heights: &mut [f32], weights: &[f64], change: impl Fn(f64, f64) -> f32) {
    for (h, &w) in heights.iter_mut().zip(weights) {
        let new = change(f64::from(*h), w);
        *h = if w <= 0.0 { *h } else { new };
    }
}

/// `x.round().clamp(0.0, 255.0) as u8`, bit for bit, without the call `round` makes on a CPU
/// with no rounding instruction (TERR-37): for the values a paint dab makes (0 to 255, or NaN),
/// the whole part and a comparison of the exact remainder with one half.
fn round_weight(x: f64) -> u8 {
    let whole = x.clamp(0.0, 255.0) as u8;
    // `x - whole` is exact: both are within 256 of each other and of 0.
    if x - f64::from(whole) >= 0.5 && whole < 255 {
        whole + 1
    } else {
        whole
    }
}

fn clamp_height(h: f64) -> f32 {
    let max = f64::from(MAX_SOURCE_HEIGHT_M);
    h.clamp(-max, max) as f32
}

/// Whether `dab` reaches a sample of a tile whose last sample is `last`.
fn dab_reaches(dab: &Dab, last: usize) -> bool {
    let reaches = |c: f64| c + dab.radius >= 0.0 && c - dab.radius <= dab.spacing * last as f64;
    reaches(dab.x) && reaches(dab.z)
}

/// One dab of `op` on `tile`.
fn dab_tile(tile: &mut SourceTile, op: BrushOp, dab: &Dab) {
    match op {
        BrushOp::Hole { cut } => hole_dab(tile, cut, dab),
        BrushOp::Smooth => smooth_dab(tile, dab),
        _ => stroke_tile(tile, op, std::slice::from_ref(dab)),
    }
}

fn hole_dab(tile: &mut SourceTile, cut: bool, dab: &Dab) {
    let n = usize::from(tile.resolution);
    if !dab_reaches(dab, n - 1) {
        return;
    }
    let q = n - 1;
    let (i0, i1) = dab.span(dab.x, q - 1, true);
    let (j0, j1) = dab.span(dab.z, q - 1, true);
    for j in j0..=j1 {
        for i in i0..=i1 {
            let (x, z) = (
                (i as f64 + 0.5) * dab.spacing,
                (j as f64 + 0.5) * dab.spacing,
            );
            if dab.weight(x, z) <= 0.0 || dab.amount <= 0.0 {
                continue;
            }
            if tile.holes.is_empty() {
                if !cut {
                    continue;
                }
                tile.holes = vec![false; q * q];
            }
            tile.holes[j * q + i] = cut;
        }
    }
}

/// Fills `weights` with row `j`'s weights over the samples the brush reaches in `i0..=i1`, and
/// gives those samples, or `None` when it reaches none (TERR-37). The samples inside the inner
/// radius take weight 1 without the smoothstep, and the band's weights are worked out for the
/// whole row before any sample changes, which the compiler does several at a time. Each weight
/// is the one `Dab::weight` gives, from the same operations in the same order.
fn row_weights(
    dab: &Dab,
    j: usize,
    i0: usize,
    i1: usize,
    weights: &mut Vec<f64>,
) -> Option<(usize, usize)> {
    let z = j as f64 * dab.spacing;
    let row = dab.row(z, i0, i1)?;
    weights.clear();
    for (start, end, core) in row.parts() {
        if core {
            weights.resize(weights.len() + (end - start), 1.0);
        } else {
            dab.falloff_row(start, end, z, weights);
        }
    }
    Some(row.outer)
}

/// Smoothing: one dab at a time, since each reads the heights as the dab before left them.
fn smooth_dab(tile: &mut SourceTile, dab: &Dab) {
    let n = usize::from(tile.resolution);
    let last = n - 1;
    if !dab_reaches(dab, last) {
        return;
    }
    let (i0, i1) = dab.span(dab.x, last, false);
    let (j0, j1) = dab.span(dab.z, last, false);
    // Smoothing reads the heights as they were before this dab.
    let before_row0 = j0.saturating_sub(1);
    let before = tile.heights[before_row0 * n..((j1 + 1).min(last) + 1) * n].to_vec();
    let mut weights = Vec::new();
    for j in j0..=j1 {
        let Some((a, b)) = row_weights(dab, j, i0, i1, &mut weights) else {
            continue;
        };
        for (i, &w) in (a..=b).zip(&weights) {
            if w <= 0.0 {
                continue;
            }
            let k = dab.amount * w;
            let h = f64::from(tile.heights[j * n + i]);
            let mut sum = 0.0;
            let mut count = 0.0;
            for y in j.saturating_sub(1)..=(j + 1).min(last) {
                for x in i.saturating_sub(1)..=(i + 1).min(last) {
                    sum += f64::from(before[(y - before_row0) * n + x]);
                    count += 1.0;
                }
            }
            let mean = sum / count;
            tile.heights[j * n + i] = clamp_height(h + (mean - h) * k.min(1.0));
        }
    }
}

/// A stroke's footprint with more samples than this is shared out between threads.
const PARALLEL_SAMPLES: usize = 1 << 16;
/// Most threads a stroke on one tile uses.
const MAX_STROKE_THREADS: usize = 8;

/// Rows `row0..` of a tile: their heights and each layer's weights.
struct Band<'a> {
    row0: usize,
    heights: &'a mut [f32],
    layers: Vec<&'a mut [u8]>,
}

/// Every dab of a stroke of `op` on one tile, in one pass over the footprint (TERR-37), for
/// the ops whose change to a sample reads only that sample: raise, lower, flatten and paint.
/// Each sample still takes the dabs in order, each as [`dab_tile`] gave it, so the tile is
/// the same bit for bit; the tile's rows are shared out between threads in bands when the
/// footprint is large, which changes nothing either, since no row reads another.
fn stroke_tile(tile: &mut SourceTile, op: BrushOp, dabs: &[Dab]) {
    let n = usize::from(tile.resolution);
    let last = n - 1;
    let dabs: Vec<(&Dab, [usize; 4])> = dabs
        .iter()
        .filter(|dab| dab_reaches(dab, last))
        .map(|dab| {
            let (i0, i1) = dab.span(dab.x, last, false);
            let (j0, j1) = dab.span(dab.z, last, false);
            (dab, [i0, i1, j0, j1])
        })
        .collect();
    if dabs.is_empty() {
        return;
    }
    // Paint brings its layer in for the stroke and takes it out again if it is still all 0, as
    // a dab at a time did: a layer a dab took out the next one put back, at the end again.
    let target = match op {
        BrushOp::Paint { layer } => Some(match tile.layers.iter().position(|l| l.id == layer) {
            Some(at) => at,
            None => {
                tile.layers.push(SourceLayer {
                    id: layer,
                    weights: vec![0; n * n],
                });
                tile.layers.len() - 1
            }
        }),
        _ => None,
    };
    let samples: usize = dabs
        .iter()
        // A brush narrower than a sample can reach none: `span` then gives `i0 > i1`.
        .map(|(_, [i0, i1, j0, j1])| (i1 + 1).saturating_sub(*i0) * (j1 + 1).saturating_sub(*j0))
        .sum();
    let threads = if samples >= PARALLEL_SAMPLES {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_STROKE_THREADS))
    } else {
        1
    };
    let band_rows = n.div_ceil(threads);
    let heights = tile.heights.chunks_mut(band_rows * n);
    let mut layers: Vec<_> = tile
        .layers
        .iter_mut()
        .map(|layer| layer.weights.chunks_mut(band_rows * n))
        .collect();
    let mut bands = Vec::with_capacity(threads);
    for rows in heights {
        bands.push(Band {
            row0: bands.len() * band_rows,
            heights: rows,
            layers: layers
                .iter_mut()
                .map(|chunks| chunks.next().expect("a layer has a weight a sample"))
                .collect(),
        });
    }
    let dabs = &dabs;
    let run = move |mut band: Band<'_>| {
        let rows = band.heights.len() / n;
        let mut weights = Vec::new();
        for (dab, [i0, i1, j0, j1]) in dabs {
            let first = (*j0).max(band.row0);
            let end = (j1 + 1).min(band.row0 + rows);
            for j in first..end {
                let Some((a, b)) = row_weights(dab, j, *i0, *i1, &mut weights) else {
                    continue;
                };
                let at = (j - band.row0) * n + a;
                brush_row(
                    op,
                    dab.amount,
                    &weights,
                    at..=at + (b - a),
                    &mut band,
                    target,
                );
            }
        }
    };
    if bands.len() == 1 {
        bands.into_iter().for_each(run);
    } else {
        std::thread::scope(|scope| {
            for band in bands {
                scope.spawn(move || run(band));
            }
        });
    }
    if let Some(t) = target.filter(|t| tile.layers[*t].weights.iter().all(|w| *w == 0)) {
        tile.layers.remove(t);
    }
}

/// One dab's change to the samples `at` of a band, whose weights are `weights`; a sample
/// weighed 0 is left as it was.
fn brush_row(
    op: BrushOp,
    amount: f64,
    weights: &[f64],
    at: std::ops::RangeInclusive<usize>,
    band: &mut Band<'_>,
    target: Option<usize>,
) {
    match op {
        BrushOp::Raise => brush_heights(&mut band.heights[at], weights, |h, w| {
            clamp_height(h + amount * w)
        }),
        BrushOp::Lower => brush_heights(&mut band.heights[at], weights, |h, w| {
            clamp_height(h - amount * w)
        }),
        BrushOp::Flatten { height_m } => {
            let to = f64::from(height_m);
            brush_heights(&mut band.heights[at], weights, |h, w| {
                clamp_height(h + (to - h) * (amount * w).min(1.0))
            });
        }
        BrushOp::Paint { .. } => {
            // Each layer's weight at a sample reads only itself and the brush, so the layers
            // go one at a time along the row.
            let t = target.unwrap_or(0);
            for (index, layer) in band.layers.iter_mut().enumerate() {
                let values = &mut layer[at.clone()];
                for (value, &w) in values.iter_mut().zip(weights) {
                    let k = (amount * w).min(1.0);
                    let v = f64::from(*value);
                    let next = if index == t {
                        v + (255.0 - v) * k
                    } else {
                        v * (1.0 - k)
                    };
                    let new = round_weight(next);
                    *value = if w <= 0.0 { *value } else { new };
                }
            }
        }
        BrushOp::Smooth | BrushOp::Hole { .. } | BrushOp::Erode(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_terrain::TerrainLayerId;

    /// SplitMix64, for the test's dabs.
    struct Mix(u64);

    impl Mix {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// The dab kernel as TERR-26 built it: every sample of the square footprint weighed with
    /// `Dab::weight`. TERR-37's kernel must give the same tiles, bit for bit.
    fn reference_dab(tile: &mut SourceTile, op: BrushOp, dab: &Dab) {
        let n = usize::from(tile.resolution);
        let last = n - 1;
        let reaches = |c: f64| c + dab.radius >= 0.0 && c - dab.radius <= dab.spacing * last as f64;
        if !(reaches(dab.x) && reaches(dab.z)) {
            return;
        }
        let (i0, i1) = dab.span(dab.x, last, false);
        let (j0, j1) = dab.span(dab.z, last, false);
        let before: Vec<f32> = if op == BrushOp::Smooth {
            let (a0, a1) = (j0.saturating_sub(1), (j1 + 1).min(last));
            tile.heights[a0 * n..(a1 + 1) * n].to_vec()
        } else {
            Vec::new()
        };
        let before_row0 = j0.saturating_sub(1);
        let target = match op {
            BrushOp::Paint { layer } => {
                Some(match tile.layers.iter().position(|l| l.id == layer) {
                    Some(at) => at,
                    None => {
                        tile.layers.push(SourceLayer {
                            id: layer,
                            weights: vec![0; n * n],
                        });
                        tile.layers.len() - 1
                    }
                })
            }
            _ => None,
        };
        for j in j0..=j1 {
            for i in i0..=i1 {
                let w = dab.weight(i as f64 * dab.spacing, j as f64 * dab.spacing);
                if w <= 0.0 {
                    continue;
                }
                let k = dab.amount * w;
                let at = j * n + i;
                let h = f64::from(tile.heights[at]);
                match op {
                    BrushOp::Raise => tile.heights[at] = clamp_height(h + k),
                    BrushOp::Lower => tile.heights[at] = clamp_height(h - k),
                    BrushOp::Flatten { height_m } => {
                        tile.heights[at] = clamp_height(h + (f64::from(height_m) - h) * k.min(1.0));
                    }
                    BrushOp::Smooth => {
                        let mut sum = 0.0;
                        let mut count = 0.0;
                        for y in j.saturating_sub(1)..=(j + 1).min(last) {
                            for x in i.saturating_sub(1)..=(i + 1).min(last) {
                                sum += f64::from(before[(y - before_row0) * n + x]);
                                count += 1.0;
                            }
                        }
                        let mean = sum / count;
                        tile.heights[at] = clamp_height(h + (mean - h) * k.min(1.0));
                    }
                    BrushOp::Paint { .. } => {
                        let t = target.unwrap_or(0);
                        let k = k.min(1.0);
                        for (index, layer) in tile.layers.iter_mut().enumerate() {
                            let v = f64::from(layer.weights[at]);
                            let next = if index == t {
                                v + (255.0 - v) * k
                            } else {
                                v * (1.0 - k)
                            };
                            layer.weights[at] = next.round().clamp(0.0, 255.0) as u8;
                        }
                    }
                    BrushOp::Hole { .. } | BrushOp::Erode(_) => {}
                }
            }
        }
        if let Some(t) = target.filter(|t| tile.layers[*t].weights.iter().all(|w| *w == 0)) {
            tile.layers.remove(t);
        }
    }

    fn tile(res: u16, rng: &mut Mix) -> SourceTile {
        let cell = CellId::new(0, 3, 4, 0).unwrap();
        let mut tile = SourceTile::from_fn(cell, res, |i, j| {
            if (i + j) % 17 == 0 {
                -0.0
            } else {
                ((i as f64 * 0.37).sin() * 9.0 + j as f64 * 0.11) as f32
            }
        });
        let n = usize::from(res);
        for id in 0..3u16 {
            tile.layers.push(SourceLayer {
                id: TerrainLayerId(id),
                weights: (0..n * n).map(|_| (rng.next() % 256) as u8).collect(),
            });
        }
        tile
    }

    fn bits(tile: &SourceTile) -> (Vec<u32>, Vec<(TerrainLayerId, Vec<u8>)>) {
        (
            tile.heights.iter().map(|h| h.to_bits()).collect(),
            tile.layers
                .iter()
                .map(|l| (l.id, l.weights.clone()))
                .collect(),
        )
    }

    /// TERR-37: the row kernel gives every brush the same tiles as the square kernel, bit for
    /// bit: every op but holes (which keep the square walk), brushes off the tile's edges,
    /// hard and soft edges, radii of a fraction of a sample to many tiles, and odd spacings.
    #[test]
    fn the_row_kernel_gives_the_square_kernels_tiles_bit_for_bit() {
        let mut rng = Mix(0x7E44_0037);
        for round in 0..600 {
            let res: u16 = [9, 33, 129, 257][round % 4];
            let spacing = [1.0, 0.125, 0.3, 2.5, 1.0 / 3.0][(rng.next() % 5) as usize];
            let side = spacing * f64::from(res - 1);
            let radius = match rng.next() % 4 {
                0 => rng.range(0.01, 2.0) * spacing,
                1 => rng.range(0.5, 0.6) * side,
                2 => rng.range(1.0, 3.0) * side,
                _ => rng.range(1.0, 40.0),
            };
            let falloff = match rng.next() % 4 {
                0 => 0.0,
                1 => 1.0,
                _ => rng.range(0.0, 1.0),
            };
            let op = match rng.next() % 6 {
                0 => BrushOp::Raise,
                1 => BrushOp::Lower,
                2 => BrushOp::Smooth,
                3 => BrushOp::Flatten {
                    height_m: rng.range(-20.0, 20.0) as f32,
                },
                4 => BrushOp::Paint {
                    layer: TerrainLayerId((rng.next() % 5) as u16),
                },
                _ => BrushOp::Paint {
                    layer: TerrainLayerId(1),
                },
            };
            // Centres on sample points and half-way between them, as well as anywhere.
            let mut centre = || match rng.next() % 3 {
                0 => (rng.next() % u64::from(res)) as f64 * spacing,
                1 => ((rng.next() % u64::from(res)) as f64 + 0.5) * spacing,
                _ => rng.range(-0.3 * side, 1.3 * side),
            };
            let dab = Dab {
                x: centre(),
                z: centre(),
                radius,
                inner: radius * (1.0 - falloff),
                amount: match op {
                    BrushOp::Raise | BrushOp::Lower => rng.range(0.0, 10.0),
                    _ => rng.range(0.0, 1.2),
                },
                spacing,
            };
            let base = tile(res, &mut rng);
            let (mut fast, mut slow) = (base.clone(), base);
            dab_tile(&mut fast, op, &dab);
            reference_dab(&mut slow, op, &dab);
            assert!(
                bits(&fast) == bits(&slow),
                "round {round}: {op:?} at ({}, {}) r {radius} inner {} spacing {spacing}",
                dab.x,
                dab.z,
                dab.inner
            );
        }
    }

    /// TERR-37: a whole stroke on a tile in one pass, its rows shared out between threads,
    /// gives the tile the square kernel gives it dab after dab, bit for bit, paint's added
    /// layer included (kept, or taken out when the stroke leaves it all 0).
    #[test]
    fn a_stroke_in_one_pass_is_its_dabs_one_after_another_bit_for_bit() {
        let mut rng = Mix(0x7E44_003A);
        for round in 0..40 {
            let res: u16 = [129, 257, 513][round % 3];
            let spacing = [0.25, 1.0, 0.3][(rng.next() % 3) as usize];
            let side = spacing * f64::from(res - 1);
            let op = match rng.next() % 5 {
                0 => BrushOp::Raise,
                1 => BrushOp::Lower,
                2 => BrushOp::Flatten {
                    height_m: rng.range(-20.0, 20.0) as f32,
                },
                3 => BrushOp::Paint {
                    layer: TerrainLayerId(7),
                },
                _ => BrushOp::Paint {
                    layer: TerrainLayerId(1),
                },
            };
            let radius = rng.range(0.1, 0.6) * side;
            let falloff = rng.range(0.0, 1.0);
            // Pressure 0 on some strokes: paint's new layer stays all 0 and goes again.
            let pressure = if round % 7 == 0 { 0.0 } else { 1.0 };
            let dabs: Vec<Dab> = (0..1 + rng.next() % 24)
                .map(|_| Dab {
                    x: rng.range(-0.2 * side, 1.2 * side),
                    z: rng.range(-0.2 * side, 1.2 * side),
                    radius,
                    inner: radius * (1.0 - falloff),
                    amount: pressure
                        * match op {
                            BrushOp::Raise | BrushOp::Lower => rng.range(0.0, 10.0),
                            _ => rng.range(0.0, 1.0),
                        },
                    spacing,
                })
                .collect();
            let base = tile(res, &mut rng);
            let (mut fast, mut slow) = (base.clone(), base);
            stroke_tile(&mut fast, op, &dabs);
            for dab in &dabs {
                reference_dab(&mut slow, op, dab);
            }
            assert!(bits(&fast) == bits(&slow), "round {round}: {op:?}");
        }
    }

    /// TERR-37: `round_weight` is `round`, clamp and cast, on halves, near-halves, the ends,
    /// out of range and NaN.
    #[test]
    fn round_weight_is_round_clamp_and_cast() {
        let reference = |x: f64| x.round().clamp(0.0, 255.0) as u8;
        let mut values = vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0, 1e300];
        for whole in -3..260 {
            let w = f64::from(whole);
            for x in [w, w + 0.5, w - 0.5, w + 0.25, w + 0.75] {
                values.extend([x, x.next_up(), x.next_down()]);
            }
        }
        let mut rng = Mix(0x7E44_0039);
        values.extend((0..100_000).map(|_| rng.range(-2.0, 258.0)));
        for x in values {
            assert_eq!(round_weight(x), reference(x), "{x:?}");
        }
    }

    /// TERR-37: a row's spans are exactly the samples `Dab::weight` weighs above 0 by
    /// distance and those it weighs 1.
    #[test]
    fn a_rows_spans_are_the_samples_the_weight_gives() {
        let mut rng = Mix(0x7E44_0038);
        for _ in 0..2000 {
            let spacing = rng.range(0.05, 3.0);
            let radius = rng.range(0.01, 60.0);
            let dab = Dab {
                x: rng.range(-50.0, 150.0),
                z: rng.range(-50.0, 150.0),
                radius,
                inner: radius * [0.0, 1.0, rng.range(0.0, 1.0)][(rng.next() % 3) as usize],
                amount: 1.0,
                spacing,
            };
            let hi = (rng.next() % 200) as usize;
            let lo = (rng.next() % 40) as usize;
            let j = rng.next() % 200;
            let z = j as f64 * spacing;
            let row = dab.row(z, lo, hi);
            let r2 = radius * radius;
            for i in lo..=hi {
                let x = i as f64 * spacing;
                let inside = dab.d2(x, z) <= r2;
                let one = dab.weight(x, z) == 1.0 && inside && dab.d2(x, z).sqrt() <= dab.inner;
                let in_outer = row.is_some_and(|r| r.outer.0 <= i && i <= r.outer.1);
                let in_inner = row.is_some_and(|r| r.inner.is_some_and(|(c, d)| c <= i && i <= d));
                assert_eq!(in_outer, inside, "{i} {dab:?}");
                assert_eq!(in_inner, one, "{i} {dab:?}");
            }
        }
    }
}
