//! The manifest writer: [`ManifestBuilder`] collects a world's layers and each cell's payloads,
//! dependencies, height range and flags, in any order, and [`ManifestBuilder::finish`] writes
//! the one valid encoding of that content (`euc_world::manifest` documents the layout).
//!
//! Nothing is checked until `finish`, and `finish` sorts everything itself, so the bytes depend
//! on what was added and never on the order it was added in: two cooks of the same world, on
//! one machine or eight, give the same file (module invariant 6).

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_world::manifest::layout::*;
use euc_world::manifest::{
    layer_kind_to_u8, MANIFEST_MAGIC, MANIFEST_SCHEMA_HASH, MANIFEST_VERSION,
};
use euc_world::{
    CellId, DataLayerId, GridDesc, ManifestLayer, PayloadRecord, WorldError, WorldManifest,
    MAX_LAYERS,
};

/// Why a manifest cannot be written.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ManifestError {
    #[error("bad cell grid: {0}")]
    BadGrid(String),
    #[error("data layer {0:?} was added twice with different values")]
    LayerConflict(DataLayerId),
    #[error("{0} data layers is above the manifest's {MAX_LAYERS}")]
    TooManyLayers(usize),
    #[error("cell {0} is not in the world's grid")]
    CellOutsideGrid(CellId),
    #[error("cell {cell} has a payload in data layer {layer:?}, which was never added")]
    UnknownLayer { cell: CellId, layer: DataLayerId },
    #[error("cell {0} has a payload or a dependency with no asset id")]
    NoAsset(CellId),
    #[error("cell {0} has the same payload twice with different sizes")]
    PayloadConflict(CellId),
    #[error("cell {0} has a height range that is not finite")]
    BadHeight(CellId),
    #[error("cell {0} has more than 65,535 payloads or dependencies")]
    TooManyEntries(CellId),
    #[error("cell {0}'s payloads total 4 GiB or more")]
    CellTooLarge(CellId),
    #[error("the world has more than {0}")]
    TooMany(&'static str),
    /// The written bytes did not pass the reader. A bug in the writer, never the caller's.
    #[error("the written manifest does not read back: {0}")]
    Unreadable(String),
}

#[derive(Clone, Debug, Default)]
struct CellEntry {
    flags: u16,
    height: Option<(f32, f32)>,
    bad_height: bool,
    payloads: Vec<PayloadRecord>,
    deps: Vec<AssetId>,
}

/// Collects a world's manifest content and writes it.
#[derive(Clone, Debug)]
pub struct ManifestBuilder {
    grid: GridDesc,
    layers: Vec<ManifestLayer>,
    /// Keyed by the packed id; `finish` reorders by Morton key.
    cells: BTreeMap<CellId, CellEntry>,
}

impl ManifestBuilder {
    /// A builder for a world on `grid`.
    pub fn new(grid: GridDesc) -> Self {
        Self {
            grid,
            layers: Vec::new(),
            cells: BTreeMap::new(),
        }
    }

    /// Declares a data layer. Adding the same layer again with the same values is fine.
    pub fn add_layer(&mut self, layer: ManifestLayer) -> &mut Self {
        self.layers.push(layer);
        self
    }

    /// Adds a payload to `cell`. Adding the same payload again is fine.
    pub fn add_payload(&mut self, cell: CellId, payload: PayloadRecord) -> &mut Self {
        self.cells.entry(cell).or_default().payloads.push(payload);
        self
    }

    /// Records that `cell`'s content depends on `asset`.
    pub fn add_dependency(&mut self, cell: CellId, asset: AssetId) -> &mut Self {
        self.cells.entry(cell).or_default().deps.push(asset);
        self
    }

    /// Grows `cell`'s height range to include `min_y..=max_y` (metres). A cell nobody gives a
    /// height has the range `0..=0`. A height of -0.0 counts as +0.0: `f32::min` and `f32::max`
    /// may return either zero when both meet, and the manifest has one encoding for every
    /// value, so only +0.0 is ever kept or written.
    pub fn include_height(&mut self, cell: CellId, min_y: f32, max_y: f32) -> &mut Self {
        let entry = self.cells.entry(cell).or_default();
        if !(min_y.is_finite() && max_y.is_finite()) {
            entry.bad_height = true;
            return self;
        }
        // Adding +0.0 turns -0.0 into +0.0 and leaves every other finite value as it is.
        let (min_y, max_y) = (min_y + 0.0, max_y + 0.0);
        let (lo, hi) = (min_y.min(max_y), min_y.max(max_y));
        entry.height = Some(match entry.height {
            Some((a, b)) => (a.min(lo), b.max(hi)),
            None => (lo, hi),
        });
        self
    }

    /// Sets flag bits on `cell` (`euc_world::CELL_FLAG_VERTICAL` and bits other modules
    /// define). Bits only accumulate.
    pub fn add_flags(&mut self, cell: CellId, flags: u16) -> &mut Self {
        self.cells.entry(cell).or_default().flags |= flags;
        self
    }

    /// Number of cells that have anything.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Checks the content and writes the manifest. When several things are wrong, the error is
    /// the same whatever order they were added in.
    pub fn finish(&self) -> Result<Vec<u8>, ManifestError> {
        if let Err(WorldError::BadGrid(why)) = self.grid.validate() {
            return Err(ManifestError::BadGrid(why));
        }

        // Layers, ascending by id.
        let mut layers = self.layers.clone();
        layers.sort_by_key(|l| (l.id, layer_kind_to_u8(l.kind), l.priority, l.replicated));
        layers.dedup();
        if let Some(pair) = layers.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(ManifestError::LayerConflict(pair[0].id));
        }
        if layers.len() > MAX_LAYERS {
            return Err(ManifestError::TooManyLayers(layers.len()));
        }
        let layer_index = |id: DataLayerId| layers.binary_search_by_key(&id, |l| l.id).ok();

        // Cells in manifest order, each with its payloads and dependencies in theirs.
        let mut cells: Vec<(CellId, CellEntry)> = self
            .cells
            .iter()
            .map(|(id, entry)| (*id, entry.clone()))
            .collect();
        cells.sort_by_key(|(id, _)| id.morton_key());
        let mut kinds: Vec<u64> = Vec::new();
        for (id, entry) in &mut cells {
            let id = *id;
            if !self.grid.contains_cell(id) {
                return Err(ManifestError::CellOutsideGrid(id));
            }
            if entry.bad_height {
                return Err(ManifestError::BadHeight(id));
            }
            for payload in &entry.payloads {
                if payload.asset == AssetId::NONE {
                    return Err(ManifestError::NoAsset(id));
                }
                if let Some(layer) = payload.layer
                    && layer_index(layer).is_none()
                {
                    return Err(ManifestError::UnknownLayer { cell: id, layer });
                }
                kinds.push(payload.kind);
            }
            // The reader's order: kind, base content before layers, layer, asset, level.
            entry.payloads.sort_by_key(|p| {
                (
                    p.kind,
                    p.layer.map_or(0, |l| u64::from(l.0) + 1),
                    p.asset,
                    p.level,
                    p.stored_bytes,
                    p.raw_bytes,
                )
            });
            entry.payloads.dedup();
            let same_slot = |a: &PayloadRecord, b: &PayloadRecord| {
                (a.kind, a.layer, a.asset, a.level) == (b.kind, b.layer, b.asset, b.level)
            };
            if entry.payloads.windows(2).any(|w| same_slot(&w[0], &w[1])) {
                return Err(ManifestError::PayloadConflict(id));
            }
            if entry.deps.contains(&AssetId::NONE) {
                return Err(ManifestError::NoAsset(id));
            }
            entry.deps.sort_unstable();
            entry.deps.dedup();
            if entry.payloads.len() > usize::from(u16::MAX)
                || entry.deps.len() > usize::from(u16::MAX)
            {
                return Err(ManifestError::TooManyEntries(id));
            }
        }
        kinds.sort_unstable();
        kinds.dedup();
        if kinds.len() > usize::from(u16::MAX) {
            return Err(ManifestError::TooMany("65,535 payload kinds"));
        }
        let payload_total: usize = cells.iter().map(|(_, e)| e.payloads.len()).sum();
        let dep_total: usize = cells.iter().map(|(_, e)| e.deps.len()).sum();
        let (Ok(cell_count), Ok(payload_count), Ok(dep_count)) = (
            u32::try_from(cells.len()),
            u32::try_from(payload_total),
            u32::try_from(dep_total),
        ) else {
            return Err(ManifestError::TooMany(
                "4,294,967,295 cells, payloads or dependencies",
            ));
        };

        let len = HEADER_LEN
            + layers.len() * LAYER_LEN
            + kinds.len() * KIND_LEN
            + cells.len() * CELL_LEN
            + payload_total * PAYLOAD_LEN
            + dep_total * DEP_LEN;
        let mut out = vec![0u8; len];
        let put = |out: &mut [u8], at: usize, bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
        };

        put(&mut out, H_MAGIC, &MANIFEST_MAGIC);
        put(&mut out, H_VERSION, &MANIFEST_VERSION.to_le_bytes());
        put(&mut out, H_HEADER_LEN, &(HEADER_LEN as u16).to_le_bytes());
        put(&mut out, H_SCHEMA_HASH, &MANIFEST_SCHEMA_HASH.to_le_bytes());
        put(&mut out, H_LEAF_SIZE, &self.grid.leaf_size_m.to_le_bytes());
        put(
            &mut out,
            H_HALF_EXTENT,
            &self.grid.world_half_extent_m.to_le_bytes(),
        );
        put(
            &mut out,
            H_SLAB_HEIGHT,
            &self.grid.slab_height_m.to_le_bytes(),
        );
        out[H_LEVELS] = self.grid.levels;
        put(&mut out, H_CELL_COUNT, &cell_count.to_le_bytes());
        put(
            &mut out,
            H_LAYER_COUNT,
            &(layers.len() as u16).to_le_bytes(),
        );
        put(&mut out, H_KIND_COUNT, &(kinds.len() as u16).to_le_bytes());
        put(&mut out, H_PAYLOAD_COUNT, &payload_count.to_le_bytes());
        put(&mut out, H_DEP_COUNT, &dep_count.to_le_bytes());

        let mut at = HEADER_LEN;
        for layer in &layers {
            put(&mut out, at + L_ID, &layer.id.0.to_le_bytes());
            put(&mut out, at + L_PRIORITY, &layer.priority.to_le_bytes());
            out[at + L_KIND] = layer_kind_to_u8(layer.kind);
            out[at + L_FLAGS] = if layer.replicated {
                LAYER_REPLICATED
            } else {
                0
            };
            at += LAYER_LEN;
        }
        for kind in &kinds {
            put(&mut out, at, &kind.to_le_bytes());
            at += KIND_LEN;
        }
        let cells_at = at;
        let payloads_at = cells_at + cells.len() * CELL_LEN;
        let deps_at = payloads_at + payload_total * PAYLOAD_LEN;
        let (mut payload_next, mut dep_next) = (0u32, 0u32);
        for (i, (id, entry)) in cells.iter().enumerate() {
            let at = cells_at + i * CELL_LEN;
            let mut mask = 0u64;
            let mut bytes = 0u64;
            for (j, payload) in entry.payloads.iter().enumerate() {
                let at = payloads_at + (payload_next as usize + j) * PAYLOAD_LEN;
                // Both lookups succeeded above.
                let kind = kinds.binary_search(&payload.kind).unwrap_or(0) as u16;
                let layer = match payload.layer.and_then(layer_index) {
                    Some(index) => {
                        mask |= 1 << index;
                        index as u16
                    }
                    None => LAYER_NONE,
                };
                put(&mut out, at + P_ASSET, &payload.asset.0.to_le_bytes());
                put(
                    &mut out,
                    at + P_STORED_BYTES,
                    &payload.stored_bytes.to_le_bytes(),
                );
                put(&mut out, at + P_RAW_BYTES, &payload.raw_bytes.to_le_bytes());
                put(&mut out, at + P_KIND, &kind.to_le_bytes());
                put(&mut out, at + P_LAYER, &layer.to_le_bytes());
                out[at + P_LEVEL] = payload.level;
                bytes += u64::from(payload.stored_bytes);
            }
            let Ok(bytes) = u32::try_from(bytes) else {
                return Err(ManifestError::CellTooLarge(*id));
            };
            for (j, dep) in entry.deps.iter().enumerate() {
                let at = deps_at + (dep_next as usize + j) * DEP_LEN;
                put(&mut out, at, &dep.0.to_le_bytes());
            }
            let (min_y, max_y) = entry.height.unwrap_or((0.0, 0.0));
            put(&mut out, at + C_ID, &id.to_bits().to_le_bytes());
            put(&mut out, at + C_LAYERS_MASK, &mask.to_le_bytes());
            put(&mut out, at + C_PAYLOAD_FIRST, &payload_next.to_le_bytes());
            put(
                &mut out,
                at + C_PAYLOAD_COUNT,
                &(entry.payloads.len() as u16).to_le_bytes(),
            );
            put(&mut out, at + C_FLAGS, &entry.flags.to_le_bytes());
            put(&mut out, at + C_DEP_FIRST, &dep_next.to_le_bytes());
            put(
                &mut out,
                at + C_DEP_COUNT,
                &(entry.deps.len() as u16).to_le_bytes(),
            );
            put(&mut out, at + C_MIN_Y, &min_y.to_le_bytes());
            put(&mut out, at + C_MAX_Y, &max_y.to_le_bytes());
            put(&mut out, at + C_BYTES, &bytes.to_le_bytes());
            payload_next += entry.payloads.len() as u32;
            dep_next += entry.deps.len() as u32;
        }

        // The writer and the reader must agree: nothing leaves the cook that does not open.
        if let Err(err) = WorldManifest::open(out.as_slice()) {
            return Err(ManifestError::Unreadable(err.to_string()));
        }
        Ok(out)
    }
}
