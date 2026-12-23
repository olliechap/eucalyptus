//! Edits to a chunked map's cells at run time (TILE-17, TILE-20): what
//! [`StreamedTileMap::set_tile`](crate::StreamedTileMap::set_tile) and
//! [`set_value`](crate::StreamedTileMap::set_value) keep, and [`TileEdits`], how a save holds
//! them.
//!
//! An edit is kept beside the cooked chunks as a delta, never written into them, so a chunk may
//! be dropped and read again under it. A layer held whole, because it is small or has parallax, is
//! edited the same way, by the chunks its cells would be cut into. Whether an edit is taken, and
//! what it costs, depend only on the map and the edits before it, never on which chunks are
//! resident.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::chunked::{cell_index, chunk_width};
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

/// A layer's columns and rows, streamed or not.
fn size(map: &ChunkedMap, layer: LayerRef) -> Result<(u32, u32), TilemapError> {
    let asset = map.asset();
    match layer {
        LayerRef::Tile(i) => {
            let layer = asset.map.layers.get(usize::from(i));
            layer.map(|l| (l.tiles.width, l.tiles.height))
        }
        LayerRef::Value(i) => {
            let layer = asset.values.get(usize::from(i));
            layer.map(|l| (l.width, l.height))
        }
    }
    .ok_or_else(|| refuse(format!("the map has no layer {layer:?}")))
}

/// The chunk of a cell and its place in it; refuses a layer the map does not have and a cell
/// off it.
fn locate(
    map: &ChunkedMap,
    layer: LayerRef,
    (col, row): (i64, i64),
) -> Result<(ChunkKey, u16), TilemapError> {
    let (width, height) = size(map, layer)?;
    if !(0..i64::from(width)).contains(&col) || !(0..i64::from(height)).contains(&row) {
        return Err(refuse(format!(
            "cell {col},{row} is off {layer:?}, {width}x{height} cells"
        )));
    }
    let c = map.chunk_cells();
    let (col, row) = (col as u32, row as u32);
    let key = ChunkKey {
        layer,
        chunk: (col / c, row / c),
    };
    // A chunk is at most 256 cells a side, so a place in it fits 16 bits.
    Ok((key, cell_index(c, width, col, row) as u16))
}

impl EditStore {
    pub(crate) fn chunk(&self, key: ChunkKey) -> Option<&ChunkEdits> {
        self.chunks.get(&key)
    }

    /// The chunks of `layer` with an edited cell, in key order.
    fn layer(&self, layer: LayerRef) -> impl Iterator<Item = (&ChunkKey, &ChunkEdits)> {
        let first = ChunkKey {
            layer,
            chunk: (0, 0),
        };
        let from = self.chunks.range(first..);
        from.take_while(move |(key, _)| key.layer == layer)
    }

    /// Whether a cell of `layer` is edited.
    pub(crate) fn any_in(&self, layer: LayerRef) -> bool {
        self.layer(layer).next().is_some()
    }

    pub(crate) fn cells(&self) -> usize {
        self.cells
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.cells as u64 * EDIT_CELL_BYTES + self.chunks.len() as u64 * EDIT_CHUNK_BYTES
    }

    /// Keeps `edit` for a cell. Refuses a layer the map does not have, a cell off it, a tile
    /// past its layer's set, a flip above 7, and a cell not edited before that would take the edits
    /// past `limit` bytes; what was kept stays as it was.
    pub(crate) fn set(
        &mut self,
        map: &ChunkedMap,
        layer: LayerRef,
        at: (i64, i64),
        edit: CellEdit,
        limit: u64,
    ) -> Result<(), TilemapError> {
        let (key, at) = locate(map, layer, at)?;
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

    /// Forgets the edit of a cell, and with a chunk's last one what the chunk cost. False when the
    /// cell was not edited; refuses a layer the map does not have and a cell off it.
    pub(crate) fn forget(
        &mut self,
        map: &ChunkedMap,
        layer: LayerRef,
        at: (i64, i64),
    ) -> Result<bool, TilemapError> {
        let (key, at) = locate(map, layer, at)?;
        let Some(chunk) = self.chunks.get_mut(&key) else {
            return Ok(false);
        };
        let edited = chunk.remove(&at).is_some();
        if chunk.is_empty() {
            self.chunks.remove(&key);
        }
        self.cells -= usize::from(edited);
        Ok(edited)
    }

    pub(crate) fn save(&self, map: &ChunkedMap) -> TileEdits {
        let c = map.chunk_cells();
        let asset = map.asset();
        // A layer past what a `LayerRef` can name takes no edits.
        let tiles = (0..=u16::MAX).take(asset.map.layers.len());
        let values = (0..=u16::MAX).take(asset.values.len());
        let mut layers = Vec::new();
        for layer in tiles.map(LayerRef::Tile).chain(values.map(LayerRef::Value)) {
            let Ok((width, height)) = size(map, layer) else {
                continue;
            };
            let mut cells = Vec::new();
            for (key, edits) in self.layer(layer) {
                let w = chunk_width(c, width, key.chunk.0);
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
                layer,
                width,
                height,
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
            let (width, height) = size(map, layer)?;
            if (width, height) != (saved.width, saved.height) {
                return Err(refuse(format!(
                    "{layer:?} was {}x{} cells when saved and is {width}x{height}",
                    saved.width, saved.height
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
