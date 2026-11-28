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
use euc_world::{CellId, GridDesc};

use crate::{
    encode_edits, erode_sources, read_source_dir, write_source_dir, write_source_dir_in_content,
    FoliageScatter, RoadCurve, SaveReport, ScatterExclusion, SourceLayer, SourceMeta, SourceSet,
    SourceTile, TerrainCook, TerrainCookError, TerrainCooker, MAX_SOURCE_HEIGHT_M,
};
use crate::{ErodeRegion, Erosion};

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
        let mut work: BTreeMap<CellId, SourceTile> = BTreeMap::new();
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
                let tile = work.entry(cell).or_insert_with(|| source.clone());
                let min = cell.bounds(&grid).min.0;
                let brush = Dab {
                    x: dab.x - min.x,
                    z: dab.z - min.z,
                    radius,
                    inner,
                    amount,
                    spacing: grid.leaf_size_m / f64::from(tile.resolution - 1),
                };
                dab_tile(tile, stroke.op, &brush);
            }
        }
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
}

fn clamp_height(h: f64) -> f32 {
    let max = f64::from(MAX_SOURCE_HEIGHT_M);
    h.clamp(-max, max) as f32
}

fn dab_tile(tile: &mut SourceTile, op: BrushOp, dab: &Dab) {
    let n = usize::from(tile.resolution);
    let last = n - 1;
    let reaches = |c: f64| c + dab.radius >= 0.0 && c - dab.radius <= dab.spacing * last as f64;
    if !(reaches(dab.x) && reaches(dab.z)) {
        return;
    }
    if let BrushOp::Hole { cut } = op {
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
        return;
    }
    let (i0, i1) = dab.span(dab.x, last, false);
    let (j0, j1) = dab.span(dab.z, last, false);
    // Smoothing reads the heights as they were before this dab.
    let before: Vec<f32> = if op == BrushOp::Smooth {
        let (a0, a1) = (j0.saturating_sub(1), (j1 + 1).min(last));
        tile.heights[a0 * n..(a1 + 1) * n].to_vec()
    } else {
        Vec::new()
    };
    let before_row0 = j0.saturating_sub(1);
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
    // A layer the dab added but left at zero everywhere is taken out again.
    if let Some(t) = target.filter(|t| tile.layers[*t].weights.iter().all(|w| *w == 0)) {
        tile.layers.remove(t);
    }
}
