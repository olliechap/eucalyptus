//! Chunked maps (TILE-05): a cooked map whose large layers are cut into square chunks that a
//! game reads by byte range, so a map larger than memory streams around the view.
//!
//! The file is `MTCH` version 1 (extension `.tilechunks`), little-endian, in four parts:
//!
//! 1. a 32-byte header: magic, version, the chunk size in cells, the meta's length, the number
//!    of streamed layers and of chunks, and 12 zero bytes;
//! 2. the meta: the [`TileMapAsset`] as RON, each streamed layer's cells left out and its width
//!    and height kept;
//! 3. the layer table, 16 bytes per streamed layer: kind (0 tile, 1 value), flags (bit 0: flips
//!    stored), its index in the map's tile or value layers, width, height and first chunk entry;
//! 4. the chunk table, 12 bytes per chunk, row-major per layer: offset from the file's start
//!    and length. A length of 0 is a chunk whose every cell is empty, and no read is made.
//!
//! Chunk data follows in table order, so neighbouring chunks sit side by side. A tile chunk is
//! its cells as `u16`, then one byte of flips per cell when the layer stores them; a value chunk
//! is a byte per cell. Edge chunks are clipped to their layer. A package compresses the file
//! in blocks, so a chunk has no compression of its own.

use serde::{Deserialize, Serialize};

use crate::asset::{
    MAX_LAYER_CELLS, MAX_MAP_CELLS, MAX_STREAMED_LAYER_CELLS, MAX_STREAMED_MAP_CELLS,
};
use crate::{TileId, TileMapAsset, TilemapError, EMPTY_TILE};

/// The first four bytes of a chunked map.
pub const TILE_CHUNKS_MAGIC: [u8; 4] = *b"MTCH";
/// The chunked map format this build writes and reads.
pub const TILE_CHUNKS_VERSION: u16 = 1;
/// A chunked map's file extension, without its dot.
pub const TILE_CHUNKS_EXTENSION: &str = "tilechunks";
/// The longest meta a chunked map may hold (64 MiB, the import's largest file).
pub const MAX_META_BYTES: u32 = 64 << 20;

const LAYER_ENTRY_BYTES: u64 = 16;
const CHUNK_ENTRY_BYTES: u64 = 12;
/// The most streamed layers one map may hold: every tile and value layer of the import's 4096.
const MAX_STREAMED_LAYERS: u32 = 8192;
/// The most chunks one map may hold, which bounds its tables: 4 G cells in 32-cell chunks.
const MAX_CHUNK_ENTRIES: u32 = 1 << 22;

/// The largest side, in pixels, of a streamed layer past the import's limit: half of what the
/// draw's `i32` pixels hold.
const MAX_STREAMED_SIDE_PX: u64 = 1 << 30;

fn bad(message: impl Into<String>) -> TilemapError {
    TilemapError::Chunks(message.into())
}

/// How a map is cut into chunks, chosen when it is cooked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkOptions {
    /// Cells on each side of a chunk: a power of two from 16 to 256.
    pub chunk_cells: u16,
    /// The fewest cells a layer needs to be streamed; smaller layers stay in the meta.
    pub min_layer_cells: u32,
}

impl Default for ChunkOptions {
    fn default() -> Self {
        Self {
            chunk_cells: 32,
            min_layer_cells: 65_536,
        }
    }
}

impl ChunkOptions {
    /// Fails unless the chunk size is a power of two from 16 to 256.
    pub fn validate(&self) -> Result<(), TilemapError> {
        if chunk_size_ok(u32::from(self.chunk_cells)) {
            Ok(())
        } else {
            Err(bad(format!(
                "a chunk of {} cells is not a power of two from 16 to 256",
                self.chunk_cells
            )))
        }
    }

    /// The options as RON, the same text for the same options.
    pub fn to_ron(&self) -> String {
        ron::to_string(self).unwrap_or_default()
    }
}

/// Checks a streamed layer's size. A layer the import could not have made (TILE-18) must also
/// fit the draw's pixels, so what version 1 took before it still takes.
fn check_streamed_size(
    layer: LayerRef,
    (width, height): (u32, u32),
    (tile_w, tile_h): (u32, u32),
) -> Result<u64, TilemapError> {
    let cells = u64::from(width) * u64::from(height);
    if cells > MAX_STREAMED_LAYER_CELLS {
        return Err(bad(format!(
            "{layer:?} has {cells} cells, more than {MAX_STREAMED_LAYER_CELLS}"
        )));
    }
    let (w, h) = (
        u64::from(width) * u64::from(tile_w),
        u64::from(height) * u64::from(tile_h),
    );
    if cells > MAX_LAYER_CELLS && w.max(h) > MAX_STREAMED_SIDE_PX {
        return Err(bad(format!(
            "{layer:?} is {w}x{h} pixels, more than {MAX_STREAMED_SIDE_PX} on a side"
        )));
    }
    Ok(cells)
}

fn chunk_size_ok(cells: u32) -> bool {
    (16..=256).contains(&cells) && cells.is_power_of_two()
}

/// A layer of a chunked map, streamed or not: a tile layer by its index in
/// [`TileMap::layers`](crate::TileMap::layers), or a value layer by its index in
/// [`TileMapAsset::values`]. Tile layers sort first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LayerRef {
    Tile(u16),
    Value(u16),
}

/// One chunk of a streamed layer: its column and row among the layer's chunks. Keys sort by
/// layer, then row, then column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkKey {
    pub layer: LayerRef,
    pub chunk: (u32, u32),
}

impl Ord for ChunkKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.layer, self.chunk.1, self.chunk.0).cmp(&(other.layer, other.chunk.1, other.chunk.0))
    }
}

impl PartialOrd for ChunkKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A layer whose cells are in chunks: its size in cells and in chunks, and whether its tiles
/// carry flips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamedLayer {
    pub layer: LayerRef,
    pub width: u32,
    pub height: u32,
    pub flips: bool,
    /// Chunks across and down; edge chunks are clipped to the layer.
    pub chunks: (u32, u32),
    first_entry: u32,
}

impl StreamedLayer {
    /// The cells of chunk `chunk` across and down, clipped to the layer; `None` past its chunks.
    pub fn chunk_size(&self, chunk_cells: u32, chunk: (u32, u32)) -> Option<(u32, u32)> {
        if chunk.0 >= self.chunks.0 || chunk.1 >= self.chunks.1 {
            return None;
        }
        Some((
            chunk_cells.min(self.width - chunk.0 * chunk_cells),
            chunk_cells.min(self.height - chunk.1 * chunk_cells),
        ))
    }

    /// The bytes one chunk of `cells` cells takes.
    fn chunk_bytes(&self, cells: u64) -> u64 {
        match self.layer {
            LayerRef::Tile(_) => cells * if self.flips { 3 } else { 2 },
            LayerRef::Value(_) => cells,
        }
    }
}

/// The cells across the chunks in column `cx` of a layer `width` cells wide, which that column
/// is on.
pub(crate) fn chunk_width(chunk_cells: u32, width: u32, cx: u32) -> u32 {
    chunk_cells.min(width - cx * chunk_cells)
}

/// Where cell `col`, `row` of a layer `width` cells wide is in its chunk, row by row from the
/// chunk's corner.
pub(crate) fn cell_index(chunk_cells: u32, width: u32, col: u32, row: u32) -> u32 {
    let c = chunk_cells;
    (row % c) * chunk_width(c, width, col / c) + col % c
}

/// The cells of one chunk once read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChunkCells {
    /// Every cell empty: no read was made.
    Empty,
    Tiles {
        tiles: Vec<TileId>,
        flips: Vec<u8>,
    },
    Values(Vec<u8>),
}

impl ChunkCells {
    /// The bytes it holds.
    pub(crate) fn bytes(&self) -> u64 {
        match self {
            ChunkCells::Empty => 0,
            ChunkCells::Tiles { tiles, flips } => tiles.len() as u64 * 2 + flips.len() as u64,
            ChunkCells::Values(values) => values.len() as u64,
        }
    }

    /// The tile of cell `i`, row by row from the chunk's corner.
    pub(crate) fn tile(&self, i: usize) -> TileId {
        match self {
            ChunkCells::Tiles { tiles, .. } => tiles.get(i).copied().unwrap_or(EMPTY_TILE),
            _ => EMPTY_TILE,
        }
    }

    /// The flip of cell `i`: 0 when the layer stores none.
    pub(crate) fn flip(&self, i: usize) -> u8 {
        match self {
            ChunkCells::Tiles { flips, .. } => flips.get(i).copied().unwrap_or(0),
            _ => 0,
        }
    }

    /// The value of cell `i`.
    pub(crate) fn value(&self, i: usize) -> u8 {
        match self {
            ChunkCells::Values(values) => values.get(i).copied().unwrap_or(0),
            _ => 0,
        }
    }
}

struct Header {
    chunk_cells: u16,
    meta_len: u32,
    layers: u32,
    entries: u32,
}

impl Header {
    fn read(bytes: &[u8]) -> Result<Self, TilemapError> {
        let Some(head) = bytes.get(..ChunkedMap::HEADER_BYTES) else {
            return Err(bad(format!(
                "{} bytes is shorter than the {}-byte header",
                bytes.len(),
                ChunkedMap::HEADER_BYTES
            )));
        };
        if head[0..4] != TILE_CHUNKS_MAGIC {
            return Err(bad("not a chunked map (no MTCH magic)"));
        }
        let version = u16_at(head, 4);
        if version > TILE_CHUNKS_VERSION {
            return Err(bad(format!(
                "version {version} is newer than this build reads ({TILE_CHUNKS_VERSION})"
            )));
        }
        if version != TILE_CHUNKS_VERSION {
            return Err(bad(format!(
                "version {version} is not a chunked map version"
            )));
        }
        let header = Self {
            chunk_cells: u16_at(head, 6),
            meta_len: u32_at(head, 8),
            layers: u32_at(head, 12),
            entries: u32_at(head, 16),
        };
        if head[20..32].iter().any(|&b| b != 0) {
            return Err(bad("the header's reserved bytes are not zero"));
        }
        if !chunk_size_ok(u32::from(header.chunk_cells)) {
            return Err(bad(format!(
                "a chunk of {} cells is not a power of two from 16 to 256",
                header.chunk_cells
            )));
        }
        if header.meta_len > MAX_META_BYTES {
            return Err(bad(format!(
                "a meta of {} bytes is more than {MAX_META_BYTES}",
                header.meta_len
            )));
        }
        if header.layers > MAX_STREAMED_LAYERS {
            return Err(bad(format!(
                "{} streamed layers is more than {MAX_STREAMED_LAYERS}",
                header.layers
            )));
        }
        if header.entries > MAX_CHUNK_ENTRIES {
            return Err(bad(format!(
                "{} chunks is more than {MAX_CHUNK_ENTRIES}",
                header.entries
            )));
        }
        Ok(header)
    }

    fn prefix_len(&self) -> u64 {
        ChunkedMap::HEADER_BYTES as u64
            + u64::from(self.meta_len)
            + LAYER_ENTRY_BYTES * u64::from(self.layers)
            + CHUNK_ENTRY_BYTES * u64::from(self.entries)
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(word)
}

/// A chunked map's meta and tables: everything but the chunks' cells, which a game reads by
/// [`chunk_range`](Self::chunk_range) as it needs them.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkedMap {
    asset: TileMapAsset,
    chunk_cells: u32,
    layers: Vec<StreamedLayer>,
    entries: Vec<(u64, u32)>,
    data_end: u64,
}

impl ChunkedMap {
    /// The header's length: the first read of a chunked map.
    pub const HEADER_BYTES: usize = 32;

    /// The length of the header, meta and tables a header announces: the second read.
    /// Refuses a wrong magic, a newer version, a chunk size outside the rules and counts past
    /// the format's limits.
    pub fn prefix_len(header: &[u8]) -> Result<u64, TilemapError> {
        Header::read(header).map(|h| h.prefix_len())
    }

    /// Reads the header, meta and tables (the file's first [`prefix_len`](Self::prefix_len)
    /// bytes, or more). Checks every count against the layers' sizes and the meta as
    /// [`TileMapAsset::validate`] does, before allocating any table, and never panics.
    pub fn decode(prefix: &[u8]) -> Result<Self, TilemapError> {
        let header = Header::read(prefix)?;
        let need = header.prefix_len();
        if (prefix.len() as u64) < need {
            return Err(bad(format!(
                "{} bytes is shorter than the {need} the header and tables take",
                prefix.len()
            )));
        }
        let chunk_cells = u32::from(header.chunk_cells);
        let mut at = Self::HEADER_BYTES;
        let meta = &prefix[at..at + header.meta_len as usize];
        at += header.meta_len as usize;
        let text = std::str::from_utf8(meta).map_err(|_| bad("the meta is not UTF-8"))?;
        let asset: TileMapAsset = ron::from_str(text).map_err(|e| bad(format!("the meta: {e}")))?;

        // The layer table: every count is checked against the meta before the chunk table is
        // read; its length is bounded by the bytes already in hand.
        let mut layers: Vec<StreamedLayer> = Vec::with_capacity(header.layers as usize);
        let mut next_entry = 0u64;
        let mut cells_total = 0u64;
        for n in 0..header.layers {
            let e = &prefix[at..at + LAYER_ENTRY_BYTES as usize];
            at += LAYER_ENTRY_BYTES as usize;
            let (kind, flags, index) = (e[0], e[1], u16_at(e, 2));
            let (width, height, first) = (u32_at(e, 4), u32_at(e, 8), u32_at(e, 12));
            let layer = match kind {
                0 => LayerRef::Tile(index),
                1 => LayerRef::Value(index),
                other => return Err(bad(format!("layer entry {n} has kind {other}"))),
            };
            if flags & !1 != 0 || (kind == 1 && flags != 0) {
                return Err(bad(format!("layer entry {n} has flags {flags:#x}")));
            }
            if layers.last().is_some_and(|last| last.layer >= layer) {
                return Err(bad(format!(
                    "layer entry {n} ({layer:?}) is out of order or repeated"
                )));
            }
            cells_total += check_streamed_size(
                layer,
                (width, height),
                (asset.tile_width, asset.tile_height),
            )?;
            if cells_total > MAX_STREAMED_MAP_CELLS {
                return Err(bad(format!(
                    "the streamed layers hold more than {MAX_STREAMED_MAP_CELLS} cells"
                )));
            }
            let (meta_w, meta_h) = match layer {
                LayerRef::Tile(i) => {
                    let Some(l) = asset.map.layers.get(usize::from(i)) else {
                        return Err(bad(format!("{layer:?} is not in the meta")));
                    };
                    if l.parallax != (1.0, 1.0) {
                        return Err(bad(format!("{layer:?} has parallax and cannot stream")));
                    }
                    (l.tiles.width, l.tiles.height)
                }
                LayerRef::Value(i) => {
                    let Some(v) = asset.values.get(usize::from(i)) else {
                        return Err(bad(format!("{layer:?} is not in the meta")));
                    };
                    if (v.cell_width, v.cell_height) != (asset.tile_width, asset.tile_height) {
                        return Err(bad(format!(
                            "{layer:?} has cells of another size than the map's tiles"
                        )));
                    }
                    (v.width, v.height)
                }
            };
            if (meta_w, meta_h) != (width, height) {
                return Err(bad(format!(
                    "{layer:?} is {width}x{height} in the table and {meta_w}x{meta_h} in the meta"
                )));
            }
            if u64::from(first) != next_entry {
                return Err(bad(format!(
                    "{layer:?} starts at chunk entry {first}, not {next_entry}"
                )));
            }
            let chunks = (width.div_ceil(chunk_cells), height.div_ceil(chunk_cells));
            next_entry += u64::from(chunks.0) * u64::from(chunks.1);
            if next_entry > u64::from(header.entries) {
                return Err(bad(format!(
                    "the layers need more than the {} chunk entries the header gives",
                    header.entries
                )));
            }
            layers.push(StreamedLayer {
                layer,
                width,
                height,
                flips: flags & 1 != 0,
                chunks,
                first_entry: first,
            });
        }
        if next_entry != u64::from(header.entries) {
            return Err(bad(format!(
                "the layers need {next_entry} chunk entries, the header gives {}",
                header.entries
            )));
        }
        asset.validate_streamed(&|r| layers.binary_search_by(|l| l.layer.cmp(&r)).is_ok())?;

        let mut entries = Vec::with_capacity(header.entries as usize);
        let mut end = need;
        for layer in &layers {
            for cy in 0..layer.chunks.1 {
                for cx in 0..layer.chunks.0 {
                    let e = &prefix[at..at + CHUNK_ENTRY_BYTES as usize];
                    at += CHUNK_ENTRY_BYTES as usize;
                    let (offset, len) = (u64_at(e, 0), u32_at(e, 8));
                    if len != 0 {
                        let (w, h) = layer.chunk_size(chunk_cells, (cx, cy)).unwrap_or((0, 0));
                        let size = layer.chunk_bytes(u64::from(w) * u64::from(h));
                        if u64::from(len) != size {
                            return Err(bad(format!(
                                "chunk {cx},{cy} of {:?} is {len} bytes, not 0 or {size}",
                                layer.layer
                            )));
                        }
                        if offset < end {
                            return Err(bad(format!(
                                "chunk {cx},{cy} of {:?} at {offset} overlaps the tables or the \
                                 chunk before it",
                                layer.layer
                            )));
                        }
                        end = offset.checked_add(u64::from(len)).ok_or_else(|| {
                            bad(format!(
                                "chunk {cx},{cy} of {:?} runs past the largest offset",
                                layer.layer
                            ))
                        })?;
                    }
                    entries.push((offset, len));
                }
            }
        }
        Ok(Self {
            asset,
            chunk_cells,
            layers,
            entries,
            data_end: end,
        })
    }

    /// The map without its streamed layers' cells: tile sets, resident layers, objects and
    /// properties, and each streamed layer's size.
    pub fn asset(&self) -> &TileMapAsset {
        &self.asset
    }

    pub(crate) fn asset_mut(&mut self) -> &mut TileMapAsset {
        &mut self.asset
    }

    /// Cells on each side of a chunk.
    pub fn chunk_cells(&self) -> u32 {
        self.chunk_cells
    }

    /// The streamed layers, tile layers first, each in index order.
    pub fn streamed(&self) -> impl Iterator<Item = StreamedLayer> + '_ {
        self.layers.iter().copied()
    }

    /// The streamed layer `layer`, if it is one.
    pub fn streamed_layer(&self, layer: LayerRef) -> Option<&StreamedLayer> {
        self.layers
            .binary_search_by(|l| l.layer.cmp(&layer))
            .ok()
            .map(|i| &self.layers[i])
    }

    /// Where chunk `key` is in the file: its offset and length. A length of 0 is an empty
    /// chunk, read without a read. `None` for a chunk the map does not have.
    pub fn chunk_range(&self, key: ChunkKey) -> Option<(u64, u32)> {
        let layer = self.streamed_layer(key.layer)?;
        layer.chunk_size(self.chunk_cells, key.chunk)?;
        let index =
            u64::from(layer.first_entry) + u64::from(key.chunk.1) * u64::from(layer.chunks.0);
        self.entries
            .get((index + u64::from(key.chunk.0)) as usize)
            .copied()
    }

    /// Where the chunk data ends: the length the file must at least have.
    pub fn data_end(&self) -> u64 {
        self.data_end
    }

    /// Reads chunk `key`'s bytes as its layer stores them: refuses a wrong length, a tile
    /// outside its layer's set and a flip above 7.
    pub(crate) fn decode_chunk(
        &self,
        key: ChunkKey,
        bytes: &[u8],
    ) -> Result<ChunkCells, TilemapError> {
        let layer = self
            .streamed_layer(key.layer)
            .ok_or_else(|| bad(format!("{:?} is not streamed", key.layer)))?;
        let (w, h) = layer
            .chunk_size(self.chunk_cells, key.chunk)
            .ok_or_else(|| bad(format!("{key:?} is past its layer")))?;
        let cells = (u64::from(w) * u64::from(h)) as usize;
        let size = layer.chunk_bytes(cells as u64);
        if bytes.len() as u64 != size {
            return Err(bad(format!(
                "{key:?} read {} bytes, not {size}",
                bytes.len()
            )));
        }
        match key.layer {
            LayerRef::Value(_) => Ok(ChunkCells::Values(bytes.to_vec())),
            LayerRef::Tile(index) => {
                let set = self
                    .asset
                    .map
                    .layers
                    .get(usize::from(index))
                    .and_then(|l| self.asset.tilesets.get(usize::from(l.tileset)));
                let count = set.map_or(0, |s| s.count);
                let mut tiles = Vec::with_capacity(cells);
                for pair in bytes[..cells * 2].as_chunks::<2>().0 {
                    let tile = u16::from_le_bytes(*pair);
                    if tile != EMPTY_TILE && u32::from(tile) >= count {
                        return Err(bad(format!(
                            "{key:?} holds tile {tile}, past the {count} of its set"
                        )));
                    }
                    tiles.push(tile);
                }
                let flips = bytes[cells * 2..].to_vec();
                if let Some(f) = flips.iter().find(|&&f| f > 7) {
                    return Err(bad(format!("{key:?} holds flip {f}, not 0 to 7")));
                }
                Ok(ChunkCells::Tiles { tiles, flips })
            }
        }
    }

    /// Reads a whole chunked map into the [`TileMapAsset`] it was written from, every chunk
    /// filled in: for tools and for maps small enough to hold whole. A map past the import's
    /// limits is refused before anything is allocated for its cells.
    pub fn load_whole(bytes: &[u8]) -> Result<TileMapAsset, TilemapError> {
        let len = Self::prefix_len(bytes)?;
        let prefix = bytes
            .get(..usize::try_from(len).unwrap_or(usize::MAX))
            .ok_or_else(|| {
                bad(format!(
                    "{} bytes is shorter than the {len} the header and tables take",
                    bytes.len()
                ))
            })?;
        let map = Self::decode(prefix)?;
        if map.data_end > bytes.len() as u64 {
            return Err(bad(format!(
                "the chunks run to byte {}, past the file's {}",
                map.data_end,
                bytes.len()
            )));
        }
        let cells = |l: &StreamedLayer| u64::from(l.width) * u64::from(l.height);
        if map.layers.iter().any(|l| cells(l) > MAX_LAYER_CELLS)
            || map.layers.iter().map(cells).sum::<u64>() > MAX_MAP_CELLS
        {
            return Err(bad(format!(
                "too large to hold whole: more than {MAX_LAYER_CELLS} cells in a layer or \
                 {MAX_MAP_CELLS} in all"
            )));
        }
        let mut asset = map.asset.clone();
        let c = map.chunk_cells;
        for layer in &map.layers {
            let cells = (u64::from(layer.width) * u64::from(layer.height)) as usize;
            let mut tiles = Vec::new();
            let mut flips = Vec::new();
            let mut values = Vec::new();
            match layer.layer {
                LayerRef::Tile(_) => {
                    tiles = vec![EMPTY_TILE; cells];
                    if layer.flips {
                        flips = vec![0; cells];
                    }
                }
                LayerRef::Value(_) => values = vec![0; cells],
            }
            for cy in 0..layer.chunks.1 {
                for cx in 0..layer.chunks.0 {
                    let key = ChunkKey {
                        layer: layer.layer,
                        chunk: (cx, cy),
                    };
                    let Some((offset, len)) = map.chunk_range(key).filter(|r| r.1 != 0) else {
                        continue;
                    };
                    let from = offset as usize;
                    let chunk = map.decode_chunk(key, &bytes[from..from + len as usize])?;
                    let (w, _) = layer.chunk_size(c, key.chunk).unwrap_or((0, 0));
                    let (x0, y0) = (cx * c, cy * c);
                    let place = |i: usize| {
                        let (dx, dy) = (i as u32 % w, i as u32 / w);
                        ((y0 + dy) * layer.width + x0 + dx) as usize
                    };
                    match chunk {
                        ChunkCells::Empty => {}
                        ChunkCells::Tiles {
                            tiles: got,
                            flips: got_flips,
                        } => {
                            for (i, t) in got.into_iter().enumerate() {
                                tiles[place(i)] = t;
                            }
                            for (i, f) in got_flips.into_iter().enumerate() {
                                flips[place(i)] = f;
                            }
                        }
                        ChunkCells::Values(got) => {
                            for (i, v) in got.into_iter().enumerate() {
                                values[place(i)] = v;
                            }
                        }
                    }
                }
            }
            match layer.layer {
                LayerRef::Tile(i) => {
                    let target = &mut asset.map.layers[usize::from(i)].tiles;
                    target.tiles = tiles;
                    target.flips = flips;
                }
                LayerRef::Value(i) => asset.values[usize::from(i)].values = values,
            }
        }
        asset.validate()?;
        Ok(asset)
    }
}

/// Writes `asset` as a chunked map (`MTCH`): its tile layers with no parallax and value layers
/// whose cells are the map's tiles, each of at least `options.min_layer_cells` cells, cut into
/// chunks; everything else stays in the meta. The same map and options give the same bytes.
pub fn write_chunked(
    asset: &TileMapAsset,
    options: &ChunkOptions,
) -> Result<Vec<u8>, TilemapError> {
    options.validate()?;
    asset.validate()?;
    let min = u64::from(options.min_layer_cells);
    let mut meta = asset.clone();
    let mut streamed = Vec::new();
    for (i, layer) in meta.map.layers.iter_mut().enumerate() {
        let tiles = &mut layer.tiles;
        let cells = u64::from(tiles.width) * u64::from(tiles.height);
        let Ok(index) = u16::try_from(i) else { break };
        if layer.parallax == (1.0, 1.0) && cells >= min {
            streamed.push((LayerRef::Tile(index), !tiles.flips.is_empty()));
            tiles.tiles = Vec::new();
            tiles.flips = Vec::new();
        }
    }
    for (i, value) in meta.values.iter_mut().enumerate() {
        let cells = u64::from(value.width) * u64::from(value.height);
        let Ok(index) = u16::try_from(i) else { break };
        let same = (value.cell_width, value.cell_height) == (asset.tile_width, asset.tile_height);
        if same && cells >= min {
            streamed.push((LayerRef::Value(index), false));
            value.values = Vec::new();
        }
    }
    write_chunked_from(&meta, &streamed, options.chunk_cells, &mut |chunk| {
        let (w, h) = (chunk.size.0 as usize, chunk.size.1);
        let rows =
            |width: u32| (0..h).map(move |dy| ((chunk.at.1 + dy) * width + chunk.at.0) as usize);
        match chunk.layer {
            LayerRef::Tile(i) => {
                let tiles = &asset.map.layers[usize::from(i)].tiles;
                for (n, from) in rows(tiles.width).enumerate() {
                    chunk.tiles[n * w..][..w].copy_from_slice(&tiles.tiles[from..from + w]);
                    if !chunk.flips.is_empty() {
                        chunk.flips[n * w..][..w].copy_from_slice(&tiles.flips[from..from + w]);
                    }
                }
            }
            LayerRef::Value(i) => {
                let values = &asset.values[usize::from(i)];
                for (n, from) in rows(values.width).enumerate() {
                    chunk.values[n * w..][..w].copy_from_slice(&values.values[from..from + w]);
                }
            }
        }
        Ok(())
    })
}

/// One chunk [`write_chunked_from`] asks its caller to fill: its layer, its top-left cell in the
/// layer, its size in cells, and its cells row by row, all empty to begin with. A tile layer has
/// `tiles`, and `flips` when it stores them; a value layer has `values`.
pub struct ChunkFill<'a> {
    pub layer: LayerRef,
    pub at: (u32, u32),
    pub size: (u32, u32),
    pub tiles: &'a mut [TileId],
    pub flips: &'a mut [u8],
    pub values: &'a mut [u8],
}

/// Writes a chunked map whose streamed layers' cells `fill` gives a chunk at a time (TILE-18), so
/// a layer larger than a [`TileMapAsset`] may hold is never in one piece. `meta` is the map with
/// each streamed layer's size and no cells; `streamed` names those layers, tile layers first,
/// each in index order, with whether it stores flips. Every size and every cell filled is checked
/// as the reader checks it. The same map and cells give the same bytes.
pub fn write_chunked_from(
    meta: &TileMapAsset,
    streamed: &[(LayerRef, bool)],
    chunk_cells: u16,
    fill: &mut dyn FnMut(ChunkFill<'_>) -> Result<(), TilemapError>,
) -> Result<Vec<u8>, TilemapError> {
    let c = u32::from(chunk_cells);
    ChunkOptions {
        chunk_cells,
        min_layer_cells: 0,
    }
    .validate()?;
    if streamed.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err(bad("the streamed layers are out of order or repeated"));
    }
    meta.validate_streamed(&|r| streamed.binary_search_by(|s| s.0.cmp(&r)).is_ok())?;
    let mut plan: Vec<StreamedLayer> = Vec::with_capacity(streamed.len());
    let mut next_entry = 0u64;
    let mut cells_total = 0u64;
    let tile = (meta.tile_width, meta.tile_height);
    for &(layer, flips) in streamed {
        let size = match layer {
            LayerRef::Tile(i) => meta
                .map
                .layers
                .get(usize::from(i))
                .filter(|l| l.parallax == (1.0, 1.0))
                .map(|l| (l.tiles.width, l.tiles.height)),
            LayerRef::Value(i) => meta
                .values
                .get(usize::from(i))
                .filter(|v| !flips && (v.cell_width, v.cell_height) == tile)
                .map(|v| (v.width, v.height)),
        };
        let Some((width, height)) = size else {
            return Err(bad(format!(
                "{layer:?} cannot stream: it is not in the map, has parallax, or has cells of \
                 another size than the map's tiles or flips"
            )));
        };
        cells_total += check_streamed_size(layer, (width, height), tile)?;
        if cells_total > MAX_STREAMED_MAP_CELLS {
            return Err(bad(format!(
                "the streamed layers hold more than {MAX_STREAMED_MAP_CELLS} cells"
            )));
        }
        let chunks = (width.div_ceil(c), height.div_ceil(c));
        let first_entry = next_entry;
        next_entry += u64::from(chunks.0) * u64::from(chunks.1);
        if next_entry > u64::from(MAX_CHUNK_ENTRIES) {
            return Err(bad(format!(
                "more than {MAX_CHUNK_ENTRIES} chunks of {c} cells; use larger chunks"
            )));
        }
        plan.push(StreamedLayer {
            layer,
            width,
            height,
            flips,
            chunks,
            first_entry: first_entry as u32,
        });
    }
    let layers = u32::try_from(plan.len())
        .ok()
        .filter(|&n| n <= MAX_STREAMED_LAYERS)
        .ok_or_else(|| bad(format!("more than {MAX_STREAMED_LAYERS} streamed layers")))?;
    let meta_text = meta.to_ron();
    let meta_len = u32::try_from(meta_text.len())
        .ok()
        .filter(|&n| n <= MAX_META_BYTES)
        .ok_or_else(|| bad(format!("a meta of {} bytes is too long", meta_text.len())))?;
    let header = Header {
        chunk_cells,
        meta_len,
        layers,
        entries: next_entry as u32,
    };
    let prefix = header.prefix_len();

    // The chunks' bytes, in table order.
    let mut table = Vec::with_capacity(next_entry as usize * CHUNK_ENTRY_BYTES as usize);
    let mut data = Vec::new();
    let (mut tiles, mut flips, mut values) = (Vec::new(), Vec::new(), Vec::new());
    for layer in &plan {
        let count = match layer.layer {
            LayerRef::Tile(i) => meta
                .tilesets
                .get(usize::from(meta.map.layers[usize::from(i)].tileset))
                .map_or(0, |s| s.count),
            LayerRef::Value(_) => 0,
        };
        for cy in 0..layer.chunks.1 {
            for cx in 0..layer.chunks.0 {
                let size = layer.chunk_size(c, (cx, cy)).unwrap_or((0, 0));
                let cells = (size.0 * size.1) as usize;
                tiles.clear();
                flips.clear();
                values.clear();
                match layer.layer {
                    LayerRef::Tile(_) => {
                        tiles.resize(cells, EMPTY_TILE);
                        flips.resize(if layer.flips { cells } else { 0 }, 0);
                    }
                    LayerRef::Value(_) => values.resize(cells, 0),
                }
                fill(ChunkFill {
                    layer: layer.layer,
                    at: (cx * c, cy * c),
                    size,
                    tiles: &mut tiles,
                    flips: &mut flips,
                    values: &mut values,
                })?;
                let off = |t: &&TileId| **t != EMPTY_TILE && u32::from(**t) >= count;
                if let Some(t) = tiles.iter().find(off) {
                    return Err(bad(format!(
                        "chunk {cx},{cy} of {:?} holds tile {t}, past the {count} of its set",
                        layer.layer
                    )));
                }
                if let Some(f) = flips.iter().find(|&&f| f > 7) {
                    return Err(bad(format!(
                        "chunk {cx},{cy} of {:?} holds flip {f}, not 0 to 7",
                        layer.layer
                    )));
                }
                let empty = tiles.iter().all(|&t| t == EMPTY_TILE)
                    && flips.iter().chain(&values).all(|&b| b == 0);
                let at = prefix + data.len() as u64;
                let start = data.len();
                if !empty {
                    data.extend(tiles.iter().flat_map(|t| t.to_le_bytes()));
                    data.extend_from_slice(&flips);
                    data.extend_from_slice(&values);
                }
                table.extend_from_slice(&at.to_le_bytes());
                table.extend_from_slice(&((data.len() - start) as u32).to_le_bytes());
            }
        }
    }

    let mut out = Vec::with_capacity(prefix as usize + data.len());
    out.extend_from_slice(&TILE_CHUNKS_MAGIC);
    out.extend_from_slice(&TILE_CHUNKS_VERSION.to_le_bytes());
    out.extend_from_slice(&header.chunk_cells.to_le_bytes());
    out.extend_from_slice(&header.meta_len.to_le_bytes());
    out.extend_from_slice(&header.layers.to_le_bytes());
    out.extend_from_slice(&header.entries.to_le_bytes());
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(meta_text.as_bytes());
    for layer in &plan {
        let (kind, index) = match layer.layer {
            LayerRef::Tile(i) => (0u8, i),
            LayerRef::Value(i) => (1u8, i),
        };
        out.push(kind);
        out.push(u8::from(layer.flips));
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&layer.width.to_le_bytes());
        out.extend_from_slice(&layer.height.to_le_bytes());
        out.extend_from_slice(&layer.first_entry.to_le_bytes());
    }
    out.extend_from_slice(&table);
    out.extend_from_slice(&data);
    Ok(out)
}
