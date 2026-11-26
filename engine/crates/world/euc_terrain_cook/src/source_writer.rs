//! Writes into source tiles from outside the editor: heights and layer weights over whole
//! cells, from a generator such as a procgen bake (PROC-21). The module spec's
//! `TerrainSourceWriter`, separate from the editor's brushes.
//!
//! A writer takes values on terrain's own source lattice ([`SourceSamples`]) and knows nothing
//! of where they came from. It never replaces bytes it did not write: a [`SourceWriteRecord`]
//! names every part (a tile's heights, or one layer's weights) it wrote last time with the
//! part's hash, and a part is replaced only when it still has that hash. A part a person
//! changed since, or one the record does not name, is kept and reported ([`KeptPart`]). A
//! layer a tile does not have yet is added, since nothing is lost by adding it.
//!
//! The result is a function of the inputs alone: cells, parts and layers are visited in
//! ascending order and nothing is hashed into a container.

use std::collections::{BTreeMap, BTreeSet};

use euc_terrain::{TerrainLayerId, HERO_TILE_RESOLUTION, MAX_TILE_LAYERS, TILE_RESOLUTION};
use euc_world::{CellId, GridDesc};
use serde::Deserialize;

use crate::spline_writer::{good_key, WrittenSpline};
use crate::{
    SourceLayer, SourceMeta, SourceSet, SourceTile, TerrainCookError, MAX_SOURCE_HEIGHT_M,
};

/// The record format this engine writes.
pub const SOURCE_WRITE_RECORD_VERSION: u32 = 1;
/// The longest writer source name.
const MAX_SOURCE_NAME: usize = 256;
/// The largest record read, in bytes.
const MAX_RECORD_BYTES: usize = 64 << 20;

/// Values on the source lattice of tiles of one resolution.
///
/// Lattice sample `(gx, gz)` is the world ground point `(gx · s − half, gz · s − half)`, where
/// `s` is `leaf_size_m / (resolution − 1)` and `half` the grid's half extent, so cell
/// `(cx, cy)` holds the samples `gx` in `cx·(n−1) ..= cx·(n−1) + n−1` (its far edge is its
/// neighbour's near edge). These are `w × h` samples from `(x, z)`, row by row (`z` outer).
#[derive(Clone, PartialEq, Debug)]
pub struct SourceSamples<T> {
    /// 129, or 513 for hero tiles.
    pub resolution: u16,
    pub x: i64,
    pub z: i64,
    pub w: u32,
    pub h: u32,
    pub values: Vec<T>,
}

impl<T: Copy> SourceSamples<T> {
    fn check(&self, resolution: u16, what: &'static str) -> Result<(), TerrainCookError> {
        if self.resolution != resolution {
            return Err(bad(what, "the samples are for tiles of another resolution"));
        }
        if self.w == 0 || self.h == 0 {
            return Err(bad(what, "the samples cover nothing"));
        }
        if self.values.len() as u64 != u64::from(self.w) * u64::from(self.h) {
            return Err(bad(what, "the values do not fill the rectangle"));
        }
        Ok(())
    }

    /// Whether every sample of `cell` is here.
    fn covers(&self, cell: CellId) -> bool {
        let q = i64::from(self.resolution) - 1;
        let (x0, z0) = (i64::from(cell.x()) * q, i64::from(cell.y()) * q);
        x0 >= self.x
            && z0 >= self.z
            && x0 + q < self.x + i64::from(self.w)
            && z0 + q < self.z + i64::from(self.h)
    }

    /// The level-0 cells of `grid` that share a sample other than an edge sample with these,
    /// ascending: a cell whose edge alone is given is not touched (its edge is its
    /// neighbour's).
    fn touched(&self, grid: &GridDesc) -> Vec<CellId> {
        let q = i64::from(self.resolution) - 1;
        let side = i64::from(grid.cells_per_side(0));
        // Cell cx's inner samples cx·q + 1 ..= cx·q + q − 1 meet start ..= start + len − 1.
        let range = |start: i64, len: u32| {
            let last = start + i64::from(len) - 1;
            let a = start - q + 1;
            let lo = a.div_euclid(q) + i64::from(a.rem_euclid(q) != 0);
            let hi = (last - 1).div_euclid(q);
            (lo.max(0), hi.min(side - 1))
        };
        let (x0, x1) = range(self.x, self.w);
        let (z0, z1) = range(self.z, self.h);
        let mut cells = Vec::new();
        for cy in z0..=z1 {
            for cx in x0..=x1 {
                if let Some(cell) = CellId::new(0, cx as u32, cy as u32, 0) {
                    cells.push(cell);
                }
            }
        }
        cells
    }

    /// `cell`'s `n × n` samples; the cell must be covered.
    fn cut(&self, cell: CellId) -> Vec<T> {
        let n = usize::from(self.resolution);
        let q = n as i64 - 1;
        let (x0, z0) = (
            i64::from(cell.x()) * q - self.x,
            i64::from(cell.y()) * q - self.z,
        );
        let w = self.w as usize;
        let mut out = Vec::with_capacity(n * n);
        for j in 0..n {
            let row = (z0 as usize + j) * w + x0 as usize;
            out.extend_from_slice(&self.values[row..row + n]);
        }
        out
    }
}

/// A part of a source tile a writer can own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum SourcePart {
    Heights,
    Layer(TerrainLayerId),
}

/// Why a writer left a part as it was.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeptBecause {
    /// The writer wrote it last time, and it has changed since: someone edited it.
    Edited,
    /// The record does not name it: it was made by hand or by another writer.
    NotWritten,
    /// The tile is of another resolution than the writer's.
    Resolution,
    /// A layer for a cell that has no tile, and no heights to make one.
    NoTile,
    /// Adding the layer would give the tile more than eight layers with weight.
    TooManyLayers,
}

/// A part a write left alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeptPart {
    pub cell: CellId,
    pub part: SourcePart,
    pub because: KeptBecause,
}

/// What a writer wrote into one cell, as the BLAKE3 of each part after the write (64 hex
/// digits): the heights' `f32` bits little-endian, or a layer's weights.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WrittenCell {
    pub cell: CellId,
    pub heights: Option<String>,
    /// Ascending by layer id.
    pub layers: Vec<(TerrainLayerId, String)>,
}

/// The parts one writer owns: what it wrote, so that the next write can tell its own bytes
/// from a person's. A project keeps it beside whatever drives the writer (a bake keeps it as
/// `bake.terrain.ron`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourceWriteRecord {
    pub version: u32,
    /// The writer's name, which a written cell's `procgen_source` carries.
    pub source: String,
    /// Ascending by cell.
    pub cells: Vec<WrittenCell>,
    /// The splines the writer's [`TerrainSplineWriter`](crate::TerrainSplineWriter) owns
    /// (PROC-20), ascending by key. Left out of the text when empty, so a record without
    /// splines reads and writes as before.
    pub splines: Vec<WrittenSpline>,
}

/// What a write did. Every list is ascending by cell, then part.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SourceWriteReport {
    /// Cells at least one of whose parts now holds other bytes.
    pub written: Vec<CellId>,
    /// Cells whose parts the writer owned and that already held these bytes.
    pub unchanged: Vec<CellId>,
    pub kept: Vec<KeptPart>,
    /// Cells only some of whose samples were given, left alone: a writer writes whole cells.
    pub partly_covered: Vec<CellId>,
}

/// The sources after a write.
#[derive(Clone, Debug)]
pub struct SourceWrite {
    pub sources: SourceSet,
    pub meta: BTreeMap<CellId, SourceMeta>,
    /// The record to keep for the next write.
    pub record: SourceWriteRecord,
    pub report: SourceWriteReport,
}

/// Writes heights and layer weights into source tiles, whole cells at a time.
#[derive(Clone, Debug)]
pub struct TerrainSourceWriter {
    grid: GridDesc,
    resolution: u16,
    source: String,
    heights: Option<SourceSamples<f32>>,
    layers: BTreeMap<TerrainLayerId, SourceSamples<u8>>,
}

pub(crate) fn bad(what: &'static str, reason: &str) -> TerrainCookError {
    TerrainCookError::SourceFile {
        path: what.to_string(),
        reason: reason.to_string(),
    }
}

pub(crate) fn good_source(source: &str) -> bool {
    !source.is_empty()
        && source.len() <= MAX_SOURCE_NAME
        && source
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

pub(crate) fn hex(hash: &blake3::Hash) -> String {
    hash.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn heights_hash(heights: &[f32]) -> String {
    let mut hasher = blake3::Hasher::new();
    for h in heights {
        hasher.update(&h.to_bits().to_le_bytes());
    }
    hex(&hasher.finalize())
}

fn weights_hash(weights: &[u8]) -> String {
    hex(&blake3::hash(weights))
}

impl TerrainSourceWriter {
    /// A writer of tiles of `resolution` (129 or 513) into `grid`, named `source`: a name of
    /// at most 256 printable ASCII characters, no quote or backslash, which written cells'
    /// metas carry as their `procgen_source`.
    pub fn new(grid: GridDesc, resolution: u16, source: &str) -> Result<Self, TerrainCookError> {
        grid.validate()
            .map_err(|err| TerrainCookError::BadGrid(err.to_string()))?;
        if resolution != TILE_RESOLUTION && resolution != HERO_TILE_RESOLUTION {
            return Err(bad("writer", "the tile resolution is not 129 or 513"));
        }
        if !good_source(source) {
            return Err(bad(
                "writer",
                "the source name is empty, too long or not printable ASCII",
            ));
        }
        Ok(Self {
            grid,
            resolution,
            source: source.to_string(),
            heights: None,
            layers: BTreeMap::new(),
        })
    }

    /// The heights to write. Refuses a second set, samples of another resolution or shape,
    /// and a height that is not a number or is beyond [`MAX_SOURCE_HEIGHT_M`].
    pub fn heights(mut self, samples: SourceSamples<f32>) -> Result<Self, TerrainCookError> {
        samples.check(self.resolution, "heights")?;
        if self.heights.is_some() {
            return Err(bad("heights", "the heights are given twice"));
        }
        if samples
            .values
            .iter()
            .any(|h| h.is_nan() || h.abs() > MAX_SOURCE_HEIGHT_M)
        {
            return Err(bad(
                "heights",
                "a height is not a number or is out of range",
            ));
        }
        self.heights = Some(samples);
        Ok(self)
    }

    /// One layer's weights to write (255 is all this layer). Refuses the unused marker, a layer
    /// given twice and samples of another resolution or shape.
    pub fn layer(
        mut self,
        id: TerrainLayerId,
        samples: SourceSamples<u8>,
    ) -> Result<Self, TerrainCookError> {
        samples.check(self.resolution, "layer")?;
        if id == TerrainLayerId::NONE {
            return Err(bad("layer", "the unused marker is not a layer"));
        }
        if self.layers.insert(id, samples).is_some() {
            return Err(bad("layer", "a layer is given twice"));
        }
        Ok(self)
    }

    /// The cells some part covers wholly, ascending.
    pub fn covered_cells(&self) -> Vec<CellId> {
        let mut cells = BTreeSet::new();
        let mut add = |cells_of: Vec<CellId>, covers: &dyn Fn(CellId) -> bool| {
            cells.extend(cells_of.into_iter().filter(|c| covers(*c)));
        };
        if let Some(h) = &self.heights {
            add(h.touched(&self.grid), &|c| h.covers(c));
        }
        for samples in self.layers.values() {
            add(samples.touched(&self.grid), &|c| samples.covers(c));
        }
        cells.into_iter().collect()
    }

    /// Writes into `sources`, whose metas are `meta`. `previous` is this writer's record from
    /// its last write, or `None` the first time (then it owns nothing and only adds). Refuses
    /// sources of another grid and a record of another writer.
    pub fn write(
        &self,
        sources: &SourceSet,
        meta: &BTreeMap<CellId, SourceMeta>,
        previous: Option<&SourceWriteRecord>,
    ) -> Result<SourceWrite, TerrainCookError> {
        if *sources.grid() != self.grid {
            return Err(TerrainCookError::BadGrid(
                "the sources are of another grid than the writer's".into(),
            ));
        }
        let mut owned: BTreeMap<CellId, WrittenCell> = BTreeMap::new();
        if let Some(record) = previous {
            if record.source != self.source {
                return Err(bad("record", "the record is another writer's"));
            }
            for cell in &record.cells {
                owned.insert(cell.cell, cell.clone());
            }
        }
        let mut tiles: BTreeMap<CellId, SourceTile> = sources
            .cells()
            .filter_map(|c| sources.tile(c).map(|t| (c, t.clone())))
            .collect();
        let mut meta = meta.clone();

        let mut partly = BTreeSet::new();
        let mut covered = BTreeSet::new();
        let mut note = |touched: Vec<CellId>, covers: &dyn Fn(CellId) -> bool| {
            for cell in touched {
                if covers(cell) {
                    covered.insert(cell);
                } else {
                    partly.insert(cell);
                }
            }
        };
        if let Some(h) = &self.heights {
            note(h.touched(&self.grid), &|c| h.covers(c));
        }
        for samples in self.layers.values() {
            note(samples.touched(&self.grid), &|c| samples.covers(c));
        }

        let mut report = SourceWriteReport::default();
        let n = usize::from(self.resolution);
        for &cell in &covered {
            let mut wrote = false;
            let mut same = false;
            let mut keep = |part, because| {
                report.kept.push(KeptPart {
                    cell,
                    part,
                    because,
                })
            };
            let entry = owned.entry(cell).or_insert_with(|| WrittenCell {
                cell,
                heights: None,
                layers: Vec::new(),
            });

            if let Some(samples) = self.heights.as_ref().filter(|s| s.covers(cell)) {
                let new = samples.cut(cell);
                let new_hash = heights_hash(&new);
                match tiles.get_mut(&cell) {
                    None => {
                        tiles.insert(
                            cell,
                            SourceTile {
                                cell,
                                resolution: self.resolution,
                                heights: new,
                                layers: Vec::new(),
                                holes: Vec::new(),
                            },
                        );
                        entry.heights = Some(new_hash);
                        meta.entry(cell).or_default().procgen_source = Some(self.source.clone());
                        wrote = true;
                    }
                    Some(tile) if tile.resolution != self.resolution => {
                        keep(SourcePart::Heights, KeptBecause::Resolution);
                    }
                    Some(tile) => {
                        let current = heights_hash(&tile.heights);
                        match &entry.heights {
                            Some(mine) if *mine == current => {
                                if new_hash == current {
                                    same = true;
                                } else {
                                    tile.heights = new;
                                    entry.heights = Some(new_hash);
                                    wrote = true;
                                }
                                meta.entry(cell).or_default().procgen_source =
                                    Some(self.source.clone());
                            }
                            Some(_) => keep(SourcePart::Heights, KeptBecause::Edited),
                            None => keep(SourcePart::Heights, KeptBecause::NotWritten),
                        }
                    }
                }
            }

            for (&id, samples) in &self.layers {
                if !samples.covers(cell) {
                    continue;
                }
                let part = SourcePart::Layer(id);
                let Some(tile) = tiles.get_mut(&cell) else {
                    keep(part, KeptBecause::NoTile);
                    continue;
                };
                if tile.resolution != self.resolution {
                    keep(part, KeptBecause::Resolution);
                    continue;
                }
                let new = samples.cut(cell);
                debug_assert_eq!(new.len(), n * n);
                let zero = new.iter().all(|w| *w == 0);
                let mine = entry
                    .layers
                    .iter()
                    .position(|(l, _)| *l == id)
                    .map(|at| (at, entry.layers[at].1.clone()));
                match tile.layers.iter().position(|l| l.id == id) {
                    None if zero => {
                        // Nothing to add, and the record no longer owns an absent layer.
                        if let Some((at, _)) = mine {
                            entry.layers.remove(at);
                        }
                    }
                    // The writer added it once and someone has taken it out since.
                    None if mine.is_some() => keep(part, KeptBecause::Edited),
                    None => {
                        let weighted = tile
                            .layers
                            .iter()
                            .filter(|l| l.weights.iter().any(|w| *w != 0))
                            .count();
                        if weighted >= MAX_TILE_LAYERS {
                            keep(part, KeptBecause::TooManyLayers);
                            continue;
                        }
                        let hash = weights_hash(&new);
                        tile.layers.push(SourceLayer { id, weights: new });
                        set_layer(&mut entry.layers, id, hash);
                        wrote = true;
                    }
                    Some(at) => {
                        let current = weights_hash(&tile.layers[at].weights);
                        match mine {
                            Some((_, hash)) if hash == current => {
                                if zero {
                                    tile.layers.remove(at);
                                    entry.layers.retain(|(l, _)| *l != id);
                                    wrote = true;
                                } else if tile.layers[at].weights == new {
                                    same = true;
                                } else {
                                    let hash = weights_hash(&new);
                                    tile.layers[at].weights = new;
                                    set_layer(&mut entry.layers, id, hash);
                                    wrote = true;
                                }
                            }
                            Some(_) => keep(part, KeptBecause::Edited),
                            None => keep(part, KeptBecause::NotWritten),
                        }
                    }
                }
            }
            if wrote {
                report.written.push(cell);
            } else if same {
                report.unchanged.push(cell);
            }
        }
        report.partly_covered = partly.difference(&covered).copied().collect();

        let record = SourceWriteRecord {
            version: SOURCE_WRITE_RECORD_VERSION,
            source: self.source.clone(),
            cells: owned
                .into_values()
                .filter(|c| c.heights.is_some() || !c.layers.is_empty())
                .collect(),
            // The tiles' writer leaves the splines to the spline writer.
            splines: previous.map(|r| r.splines.clone()).unwrap_or_default(),
        };
        let sources = SourceSet::new(self.grid, tiles.into_values().collect())?;
        Ok(SourceWrite {
            sources,
            meta,
            record,
            report,
        })
    }
}

/// Sets `id`'s hash, keeping the list ascending by id.
fn set_layer(layers: &mut Vec<(TerrainLayerId, String)>, id: TerrainLayerId, hash: String) {
    match layers.binary_search_by_key(&id, |(l, _)| *l) {
        Ok(at) => layers[at].1 = hash,
        Err(at) => layers.insert(at, (id, hash)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordFile {
    version: u32,
    source: String,
    cells: Vec<CellFile>,
    #[serde(default)]
    splines: Vec<SplineFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SplineFile {
    key: String,
    id: u32,
    hash: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CellFile {
    cell: (u32, u32),
    heights: Option<String>,
    layers: Vec<(u16, String)>,
}

pub(crate) fn good_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl SourceWriteRecord {
    /// A record that owns nothing.
    pub fn empty(source: &str) -> Self {
        Self {
            version: SOURCE_WRITE_RECORD_VERSION,
            source: source.to_string(),
            cells: Vec::new(),
            splines: Vec::new(),
        }
    }

    /// The record's text: one cell per line, written by hand so that it does not move with
    /// the RON printer.
    pub fn to_ron(&self) -> String {
        let mut text = format!(
            "(\n    version: {},\n    source: \"{}\",\n    cells: [\n",
            self.version, self.source
        );
        for cell in &self.cells {
            let heights = match &cell.heights {
                Some(hash) => format!("Some(\"{hash}\")"),
                None => "None".to_string(),
            };
            let layers: Vec<String> = cell
                .layers
                .iter()
                .map(|(id, hash)| format!("({}, \"{hash}\")", id.0))
                .collect();
            text.push_str(&format!(
                "        (cell: ({}, {}), heights: {heights}, layers: [{}]),\n",
                cell.cell.x(),
                cell.cell.y(),
                layers.join(", ")
            ));
        }
        text.push_str("    ],\n");
        if !self.splines.is_empty() {
            text.push_str("    splines: [\n");
            for spline in &self.splines {
                text.push_str(&format!(
                    "        (key: \"{}\", id: {}, hash: \"{}\"),\n",
                    spline.key, spline.id, spline.hash
                ));
            }
            text.push_str("    ],\n");
        }
        text.push_str(")\n");
        text
    }

    /// Reads a record. Refuses a newer format, a bad source name, a cell that is not a
    /// level-0 cell or is listed twice or out of order, a hash that is not 64 lowercase hex
    /// digits, and layers out of order or the unused marker; and splines whose keys are bad,
    /// repeated or out of order, or whose ids repeat.
    pub fn from_ron(text: &str) -> Result<Self, TerrainCookError> {
        let refuse = |reason: &str| Err(bad("record", reason));
        if text.len() > MAX_RECORD_BYTES {
            return refuse("the record is too large");
        }
        let file: RecordFile = ron::from_str(text).map_err(|e| bad("record", &e.to_string()))?;
        if file.version == 0 || file.version > SOURCE_WRITE_RECORD_VERSION {
            return refuse("the record's format is not one this engine reads");
        }
        if !good_source(&file.source) {
            return refuse("the source name is empty, too long or not printable ASCII");
        }
        let mut cells: Vec<WrittenCell> = Vec::with_capacity(file.cells.len());
        for c in file.cells {
            let Some(cell) = CellId::new(0, c.cell.0, c.cell.1, 0) else {
                return refuse("a cell is out of range");
            };
            if cells.last().is_some_and(|last| last.cell >= cell) {
                return refuse("the cells are not ascending");
            }
            if c.heights.as_deref().is_some_and(|h| !good_hash(h)) {
                return refuse("a hash is not 64 lowercase hex digits");
            }
            let mut layers: Vec<(TerrainLayerId, String)> = Vec::with_capacity(c.layers.len());
            for (id, hash) in c.layers {
                let id = TerrainLayerId(id);
                if id == TerrainLayerId::NONE || !good_hash(&hash) {
                    return refuse("a layer is the unused marker or its hash is bad");
                }
                if layers.last().is_some_and(|(last, _)| last.0 >= id.0) {
                    return refuse("the layers are not ascending");
                }
                layers.push((id, hash));
            }
            cells.push(WrittenCell {
                cell,
                heights: c.heights,
                layers,
            });
        }
        let mut splines: Vec<WrittenSpline> = Vec::with_capacity(file.splines.len());
        let mut ids = BTreeSet::new();
        for s in file.splines {
            if !good_key(&s.key) {
                return refuse("a spline key is empty, too long or not printable ASCII");
            }
            if splines.last().is_some_and(|last| last.key >= s.key) {
                return refuse("the spline keys are not ascending");
            }
            if !ids.insert(s.id) {
                return refuse("two splines have the same id");
            }
            if !good_hash(&s.hash) {
                return refuse("a hash is not 64 lowercase hex digits");
            }
            splines.push(WrittenSpline {
                key: s.key,
                id: s.id,
                hash: s.hash,
            });
        }
        Ok(Self {
            version: file.version,
            source: file.source,
            cells,
            splines,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 3, 64.0).unwrap()
    }

    #[test]
    fn touched_and_covered_cells_follow_the_shared_edges() {
        let samples = |x: i64, w: u32| SourceSamples {
            resolution: TILE_RESOLUTION,
            x,
            z: 0,
            w,
            h: 129,
            values: vec![0.0f32; w as usize * 129],
        };
        let cell = |x| CellId::new(0, x, 0, 0).unwrap();
        // Exactly cell 1: its edges are cells 0's and 2's too, but those are not touched.
        let s = samples(128, 129);
        assert_eq!(s.touched(&grid()), vec![cell(1)]);
        assert_eq!(
            samples(127, 131).touched(&grid()),
            vec![cell(0), cell(1), cell(2)]
        );
        assert!(s.covers(cell(1)) && !s.covers(cell(0)) && !s.covers(cell(2)));
        // One sample short of cell 1's far edge.
        assert!(!samples(128, 128).covers(cell(1)));
        // From outside the world on the left: cell 0 is touched from its second sample.
        assert_eq!(samples(-500, 502).touched(&grid()), vec![cell(0)]);
        assert!(samples(-500, 501).touched(&grid()).is_empty());
    }
}
