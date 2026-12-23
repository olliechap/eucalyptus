//! Edits to a streamed map's cells at run time (TILE-17): what
//! [`StreamedTileMap::set_tile`](crate::StreamedTileMap::set_tile) and
//! [`set_value`](crate::StreamedTileMap::set_value) keep, and [`TileEdits`], how a save holds
//! them.
//!
//! An edit is kept beside the cooked chunks as a delta, never written into them, so a chunk may
//! be dropped and read again under it. Whether an edit is taken, and what it costs, depend only
//! on the map and the edits before it, never on which chunks are resident.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::chunked::StreamedLayer;
use crate::{ChunkKey, ChunkedMap, LayerRef, TilemapError, EMPTY_TILE};

/// What one edited cell is counted as, in bytes: its entry with the map's own overhead.
pub(crate) const EDIT_CELL_BYTES: u64 = 16;
/// What each chunk with an edited cell is counted as, besides its cells.
pub(crate) const EDIT_CHUNK_BYTES: u64 = 128;

/// The edited cells of a streamed map as a save holds them
/// ([`StreamedTileMap::save_edits`](crate::StreamedTileMap::save_edits)), layers in
/// [`LayerRef`] order. Cells are kept by their place in the layer, so a map cooked again with
/// another chunk size takes them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileEdits {
    pub layers: Vec<LayerEdits>,
}

/// One layer's edited cells, with the layer's size to check them against.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerEdits {
    pub layer: LayerRef,
    pub width: u32,
    pub height: u32,
    /// Each edited cell as column, row, tile (or value) and flip, row by row.
    pub cells: Vec<(u32, u32, u16, u8)>,
}

/// One edited cell: a tile and its flip, or a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellEdit {
    pub cell: u16,
    pub flip: u8,
}

/// The edited cells of a chunk, by their place in it (row by row).
pub(crate) type ChunkEdits = BTreeMap<u16, CellEdit>;

/// The edits of a map, by chunk.
#[derive(Clone, Debug, Default)]
pub(crate) struct EditStore {
    chunks: BTreeMap<ChunkKey, ChunkEdits>,
    cells: usize,
}

fn refuse(message: String) -> TilemapError {
    TilemapError::Edit(message)
}

fn streamed(map: &ChunkedMap, layer: LayerRef) -> Result<StreamedLayer, TilemapError> {
    map.streamed_layer(layer)
        .copied()
        .ok_or_else(|| refuse(format!("{layer:?} is not a streamed layer")))
}

impl EditStore {
    pub(crate) fn chunk(&self, key: ChunkKey) -> Option<&ChunkEdits> {
        self.chunks.get(&key)
    }

    pub(crate) fn cells(&self) -> usize {
        self.cells
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.cells as u64 * EDIT_CELL_BYTES + self.chunks.len() as u64 * EDIT_CHUNK_BYTES
    }

    /// Keeps `edit` for a cell. Refuses a layer that does not stream, a cell off it, a tile past
    /// its layer's set, a flip above 7, and a cell not edited before that would take the edits
    /// past `limit` bytes; what was kept stays as it was.
    pub(crate) fn set(
        &mut self,
        map: &ChunkedMap,
        layer: LayerRef,
        (col, row): (i64, i64),
        edit: CellEdit,
        limit: u64,
    ) -> Result<(), TilemapError> {
        let streamed = streamed(map, layer)?;
        if !(0..i64::from(streamed.width)).contains(&col)
            || !(0..i64::from(streamed.height)).contains(&row)
        {
            return Err(refuse(format!(
                "cell {col},{row} is off {layer:?}, {}x{} cells",
                streamed.width, streamed.height
            )));
        }
        let CellEdit { cell, flip } = edit;
        match layer {
            LayerRef::Tile(i) => {
                let asset = map.asset();
                let set = asset.map.layers.get(usize::from(i));
                let set = set.and_then(|l| asset.tilesets.get(usize::from(l.tileset)));
                let count = set.map_or(0, |s| s.count);
                if cell != EMPTY_TILE && u32::from(cell) >= count {
                    return Err(refuse(format!(
                        "tile {cell} is past the {count} of {layer:?}'s set"
                    )));
                }
                if flip > 7 {
                    return Err(refuse(format!("flip {flip} is not 0 to 7")));
                }
            }
            LayerRef::Value(_) => {
                if cell > u16::from(u8::MAX) || flip != 0 {
                    return Err(refuse(format!(
                        "value {cell} with flip {flip} is not a value from 0 to 255"
                    )));
                }
            }
        }
        let c = map.chunk_cells();
        let (col, row) = (col as u32, row as u32);
        let key = ChunkKey {
            layer,
            chunk: (col / c, row / c),
        };
        // A chunk is at most 256 cells a side, so a place in it fits 16 bits.
        let at = streamed.cell_index(c, col, row) as u16;
        let known = self.chunks.get(&key);
        if !known.is_some_and(|cells| cells.contains_key(&at)) {
            let chunk = if known.is_none() { EDIT_CHUNK_BYTES } else { 0 };
            if self.bytes() + chunk + EDIT_CELL_BYTES > limit {
                return Err(refuse(format!(
                    "{} edited cells take all of the {limit} bytes edits may",
                    self.cells
                )));
            }
            self.cells += 1;
        }
        self.chunks.entry(key).or_default().insert(at, edit);
        Ok(())
    }

    pub(crate) fn save(&self, map: &ChunkedMap) -> TileEdits {
        let c = map.chunk_cells();
        let mut layers = Vec::new();
        for layer in map.streamed() {
            let mut cells = Vec::new();
            let chunks = self
                .chunks
                .iter()
                .filter(|(key, _)| key.layer == layer.layer);
            for (key, edits) in chunks {
                let w = layer.chunk_size(c, key.chunk).map_or(1, |s| s.0);
                for (&at, edit) in edits {
                    let at = u32::from(at);
                    cells.push((
                        key.chunk.0 * c + at % w,
                        key.chunk.1 * c + at / w,
                        edit.cell,
                        edit.flip,
                    ));
                }
            }
            if cells.is_empty() {
                continue;
            }
            cells.sort_unstable_by_key(|&(col, row, ..)| (row, col));
            layers.push(LayerEdits {
                layer: layer.layer,
                width: layer.width,
                height: layer.height,
                cells,
            });
        }
        TileEdits { layers }
    }

    /// The store a save holds, checked against `map` cell by cell.
    pub(crate) fn restore(
        map: &ChunkedMap,
        edits: &TileEdits,
        limit: u64,
    ) -> Result<Self, TilemapError> {
        let mut store = Self::default();
        let mut last = None;
        for saved in &edits.layers {
            let layer = saved.layer;
            if last.is_some_and(|last| last >= layer) {
                return Err(refuse(format!("{layer:?} is out of order or repeated")));
            }
            last = Some(layer);
            let now = streamed(map, layer)?;
            if (now.width, now.height) != (saved.width, saved.height) {
                return Err(refuse(format!(
                    "{layer:?} was {}x{} cells when saved and is {}x{}",
                    saved.width, saved.height, now.width, now.height
                )));
            }
            let mut previous = None;
            for &(col, row, cell, flip) in &saved.cells {
                if previous.is_some_and(|p| p >= (row, col)) {
                    return Err(refuse(format!(
                        "cell {col},{row} of {layer:?} is out of order or repeated"
                    )));
                }
                previous = Some((row, col));
                let at = (i64::from(col), i64::from(row));
                store.set(map, layer, at, CellEdit { cell, flip }, limit)?;
            }
        }
        Ok(store)
    }
}
