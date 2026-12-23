//! A chunked map streamed around the views (TILE-05): [`StreamedTileMap`] keeps the chunks
//! near the game's views resident, reads the rest through a [`ChunkSource`], and draws and
//! reads what it holds exactly as the whole map would.
//!
//! Load timing changes only what is drawn: a chunk not yet read draws nothing for a frame. The
//! simulation must never see that, so a game holds its fixed tick until
//! [`StreamedTileMap::ready`] says every chunk under the area the tick can read is resident.
//! All bookkeeping is in `BTreeMap`s and integer pixels, so the same calls give the same
//! results on every machine.
//!
//! A map can count its resident bytes in the IO service's residency
//! ([`StreamedTileMap::charge_to`], TILE-19); it stays the only one that drops its chunks.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_io::{IoPriority, ResidencyManager, StreamCategory};
use euc_reflect::settings::SettingValue;

use crate::chunked::{ChunkCells, StreamedLayer};
use crate::{
    clipped_range, CellGrid, ChunkKey, ChunkSource, ChunkedMap, DrawPass, LayerRef, PixelRect,
    TileDraw, TileId, TileSet, TilemapError, ANIMATE, EMPTY_TILE,
};

/// `tile.stream_budget_mb`: the most chunk bytes a streamed map keeps beyond its load areas.
pub const STREAM_BUDGET_MB: &str = "tile.stream_budget_mb";
/// `tile.stream_max_requests`: the most chunk reads a streamed map has in flight at once.
pub const STREAM_MAX_REQUESTS: &str = "tile.stream_max_requests";

const DEFAULT_BUDGET_MB: u64 = 32;
const DEFAULT_MAX_REQUESTS: usize = 16;
const MB: u64 = 1 << 20;

/// How far beyond the views chunks load, and how far they may stay, in pixels. A chunk loads
/// when it is within `load_px` of a view and drops once it is beyond `unload_px` of every view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamMargins {
    pub load_px: u32,
    pub unload_px: u32,
}

/// A cell of a streamed map: its value, not read yet, or off its layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellRead<T> {
    Cell(T),
    NotResident,
    Outside,
}

/// What one [`StreamedTileMap::update`] changed, each list in key order: chunks now resident,
/// chunks dropped, and reads that failed with why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileStreamChanges {
    pub loaded: Vec<ChunkKey>,
    pub dropped: Vec<ChunkKey>,
    pub failed: Vec<(ChunkKey, String)>,
}

impl TileStreamChanges {
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.dropped.is_empty() && self.failed.is_empty()
    }
}

/// Where a streamed map stands after its last update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileStreamStats {
    pub resident_chunks: usize,
    pub resident_bytes: u64,
    pub budget_bytes: u64,
    pub in_flight: usize,
    /// Chunks whose read failed and that are not asked for again until they leave the load
    /// areas.
    pub failed: usize,
    /// Chunks inside a view that are not resident.
    pub visible_missing: usize,
    /// The chunks inside the load areas alone take more than the budget. They stay.
    pub over_budget: bool,
}

/// A rectangle in pixels, `[x0, y0, x1, y1)`.
type Rect = [i64; 4];

fn rect(view: PixelRect, grow: u32) -> Rect {
    let g = i64::from(grow);
    [
        i64::from(view.x) - g,
        i64::from(view.y) - g,
        i64::from(view.x) + i64::from(view.w) + g,
        i64::from(view.y) + i64::from(view.h) + g,
    ]
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The cells `[a, b)` of a row of `count` cells of `size` pixels from `base` that `[lo, hi)`
/// overlaps.
fn cell_span(lo: i64, hi: i64, base: i64, size: i64, count: u32) -> Option<(u32, u32)> {
    if lo >= hi {
        return None;
    }
    let a = (lo - base).div_euclid(size).max(0);
    let b = (hi - base + size - 1)
        .div_euclid(size)
        .min(i64::from(count));
    (a < b).then_some((a as u32, b as u32))
}

/// A streamed map's entry in an IO service's residency (TILE-19): one pinned asset holding the
/// map's resident chunk bytes, forgotten when this drops.
struct Charge {
    residency: Arc<ResidencyManager>,
    id: AssetId,
    bytes: u64,
}

impl Charge {
    fn new(residency: Arc<ResidencyManager>, id: AssetId, bytes: u64) -> Self {
        // The floor holds before the entry is admitted, so nothing on another thread can evict
        // it between the admit and the pin.
        residency.set_floor(id, 1);
        let charge = Self {
            residency,
            id,
            bytes,
        };
        charge.write();
        charge
    }

    fn set(&mut self, bytes: u64) {
        if bytes != self.bytes {
            self.bytes = bytes;
            self.write();
        }
    }

    fn write(&self) {
        self.residency.admit(
            self.id,
            StreamCategory::World,
            0,
            self.bytes,
            IoPriority::Visible,
        );
        self.residency.pin(self.id, true);
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.residency.remove(self.id);
        self.residency.set_floor(self.id, 0);
    }
}

/// A [`ChunkedMap`] streamed around the game's views. Read-only: its cells are the cooked
/// map's.
pub struct StreamedTileMap {
    map: ChunkedMap,
    margins: StreamMargins,
    budget_bytes: u64,
    max_requests: usize,
    /// The streamed layer of each tile layer, by its index in the map's layers.
    tile_streamed: Vec<Option<StreamedLayer>>,
    resident: BTreeMap<ChunkKey, ChunkCells>,
    resident_bytes: u64,
    in_flight: BTreeMap<ChunkKey, u32>,
    by_id: BTreeMap<u32, ChunkKey>,
    next_id: u32,
    failed: BTreeSet<ChunkKey>,
    changes: TileStreamChanges,
    visible_missing: usize,
    over_budget: bool,
    done: Vec<(u32, Result<Vec<u8>, String>)>,
    charge: Option<Charge>,
}

impl StreamedTileMap {
    /// Streams `map` with `margins`; fails when the unload margin is less than the load margin.
    /// Nothing is resident until [`update`](Self::update) reads it.
    pub fn new(map: ChunkedMap, margins: StreamMargins) -> Result<Self, TilemapError> {
        if margins.unload_px < margins.load_px {
            return Err(TilemapError::Stream(format!(
                "an unload margin of {} px is less than the load margin of {} px",
                margins.unload_px, margins.load_px
            )));
        }
        let mut tile_streamed = vec![None; map.asset().map.layers.len()];
        for layer in map.streamed() {
            if let LayerRef::Tile(i) = layer.layer {
                tile_streamed[usize::from(i)] = Some(layer);
            }
        }
        Ok(Self {
            map,
            margins,
            budget_bytes: DEFAULT_BUDGET_MB * MB,
            max_requests: DEFAULT_MAX_REQUESTS,
            tile_streamed,
            resident: BTreeMap::new(),
            resident_bytes: 0,
            in_flight: BTreeMap::new(),
            by_id: BTreeMap::new(),
            next_id: 0,
            failed: BTreeSet::new(),
            changes: TileStreamChanges::default(),
            visible_missing: 0,
            over_budget: false,
            done: Vec::new(),
            charge: None,
        })
    }

    pub fn map(&self) -> &ChunkedMap {
        &self.map
    }

    pub fn margins(&self) -> StreamMargins {
        self.margins
    }

    /// True when chunk `key` is resident (an empty chunk counts once it is wanted).
    pub fn is_resident(&self, key: ChunkKey) -> bool {
        self.resident.contains_key(&key)
    }

    /// Applies one of this module's settings: [`STREAM_BUDGET_MB`], [`STREAM_MAX_REQUESTS`],
    /// or [`ANIMATE`] for the map's draw. True when the key is one of them and the value fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: i64, max: i64| match value {
            SettingValue::Int(v) if (min..=max).contains(v) => Some(*v),
            _ => None,
        };
        match key {
            STREAM_BUDGET_MB => int(1, 4096).is_some_and(|mb| {
                self.budget_bytes = mb as u64 * MB;
                true
            }),
            STREAM_MAX_REQUESTS => int(1, 256).is_some_and(|n| {
                self.max_requests = n as usize;
                true
            }),
            ANIMATE => self.map.asset_mut().map.apply_setting(key, value),
            _ => false,
        }
    }

    /// Counts this map's resident chunk bytes in `residency` ([`Io::residency`](euc_io::Io::residency)),
    /// so the IO overlay and `io_residency` show them: one pinned asset `id` in
    /// [`StreamCategory::World`], brought up to date by each [`update`](Self::update) and
    /// forgotten when the map drops or is charged elsewhere. Give each streamed map an id of its
    /// own, such as the map asset's.
    ///
    /// Only this map drops its chunks, by its margins and `tile.stream_budget_mb`: the residency
    /// never evicts them. Its bytes do count against the category's budget, so they can push out
    /// other world assets that nothing holds.
    pub fn charge_to(&mut self, residency: &Arc<ResidencyManager>, id: AssetId) {
        // The old entry goes first: it may be the same id in the same residency.
        self.charge = None;
        self.charge = Some(Charge::new(Arc::clone(residency), id, self.resident_bytes));
    }

    fn base(&self, layer: LayerRef, origin: (i32, i32)) -> (i64, i64) {
        let asset = self.map.asset();
        let offset = match layer {
            LayerRef::Tile(i) => asset.map.layers[usize::from(i)].offset,
            LayerRef::Value(i) => asset.values[usize::from(i)].offset,
        };
        (
            i64::from(origin.0) + i64::from(offset.0),
            i64::from(origin.1) + i64::from(offset.1),
        )
    }

    fn tile_size(&self) -> (i64, i64) {
        let asset = self.map.asset();
        (i64::from(asset.tile_width), i64::from(asset.tile_height))
    }

    /// Chunk `key`'s rectangle in pixels.
    fn chunk_rect(&self, key: ChunkKey, origin: (i32, i32)) -> Rect {
        let c = self.map.chunk_cells();
        let (tw, th) = self.tile_size();
        let (bx, by) = self.base(key.layer, origin);
        let (w, h) = self
            .map
            .streamed_layer(key.layer)
            .and_then(|l| l.chunk_size(c, key.chunk))
            .unwrap_or((0, 0));
        let x0 = bx + i64::from(key.chunk.0 * c) * tw;
        let y0 = by + i64::from(key.chunk.1 * c) * th;
        [x0, y0, x0 + i64::from(w) * tw, y0 + i64::from(h) * th]
    }

    /// Calls `f` with each chunk of `layer` that `area` overlaps, row by row.
    fn chunks_under(
        &self,
        layer: &StreamedLayer,
        area: &Rect,
        origin: (i32, i32),
        mut f: impl FnMut(ChunkKey),
    ) {
        let c = self.map.chunk_cells();
        let (tw, th) = self.tile_size();
        let (bx, by) = self.base(layer.layer, origin);
        let Some((c0, c1)) = cell_span(area[0], area[2], bx, tw, layer.width) else {
            return;
        };
        let Some((r0, r1)) = cell_span(area[1], area[3], by, th, layer.height) else {
            return;
        };
        for cy in r0 / c..=(r1 - 1) / c {
            for cx in c0 / c..=(c1 - 1) / c {
                f(ChunkKey {
                    layer: layer.layer,
                    chunk: (cx, cy),
                });
            }
        }
    }

    /// The squared distance, in doubled pixels, from chunk `key`'s centre to the nearest view's
    /// centre.
    fn distance(&self, key: ChunkKey, views: &[Rect], origin: (i32, i32)) -> i128 {
        let r = self.chunk_rect(key, origin);
        let (cx, cy) = (i128::from(r[0] + r[2]), i128::from(r[1] + r[3]));
        views
            .iter()
            .map(|v| {
                let (dx, dy) = (cx - i128::from(v[0] + v[2]), cy - i128::from(v[1] + v[3]));
                dx * dx + dy * dy
            })
            .min()
            .unwrap_or(0)
    }

    fn put(&mut self, key: ChunkKey, cells: ChunkCells) {
        self.resident_bytes += cells.bytes();
        if let Some(old) = self.resident.insert(key, cells) {
            self.resident_bytes -= old.bytes();
        }
        self.changes.loaded.push(key);
    }

    fn drop_chunk(&mut self, key: ChunkKey) {
        if let Some(old) = self.resident.remove(&key) {
            self.resident_bytes -= old.bytes();
            self.changes.dropped.push(key);
        }
    }

    /// Streams for this frame: `views` are the pixel rectangles the game draws or simulates,
    /// with the ground layer's top-left corner at `origin`. In order: takes the reads that
    /// finished (a wrong length or a bad tile is a failure); drops the chunks, and cancels the
    /// reads, wholly outside every view grown by the unload margin; asks for the chunks inside
    /// any view grown by the load margin that are not resident or in flight, nearest first
    /// (ties in key order), those inside a view urgent, at most `tile.stream_max_requests` in
    /// flight; and while the resident bytes are over `tile.stream_budget_mb`, drops the
    /// farthest chunk outside every load area. Returns what changed.
    pub fn update(
        &mut self,
        views: &[PixelRect],
        origin: (i32, i32),
        source: &mut dyn ChunkSource,
    ) -> &TileStreamChanges {
        self.changes.loaded.clear();
        self.changes.dropped.clear();
        self.changes.failed.clear();

        let seen: Vec<Rect> = views.iter().map(|v| rect(*v, 0)).collect();
        let near: Vec<Rect> = views
            .iter()
            .map(|v| rect(*v, self.margins.load_px))
            .collect();
        let kept: Vec<Rect> = views
            .iter()
            .map(|v| rect(*v, self.margins.unload_px))
            .collect();
        let keep = |this: &Self, key: ChunkKey| {
            let r = this.chunk_rect(key, origin);
            kept.iter().any(|k| overlaps(&r, k))
        };

        // 1. What arrived. A chunk that arrives already past the unload margin would be
        // dropped in step 2 at once, so it is let go here and listed neither loaded nor
        // dropped.
        let mut done = std::mem::take(&mut self.done);
        done.clear();
        source.poll(&mut done);
        for (id, result) in done.drain(..) {
            let Some(key) = self.by_id.remove(&id) else {
                continue;
            };
            self.in_flight.remove(&key);
            if !keep(self, key) {
                continue;
            }
            let cells = result.and_then(|bytes| {
                self.map
                    .decode_chunk(key, &bytes)
                    .map_err(|e| e.to_string())
            });
            match cells {
                Ok(cells) => self.put(key, cells),
                Err(why) => {
                    self.failed.insert(key);
                    self.changes.failed.push((key, why));
                }
            }
        }
        self.done = done;

        // 2. What went far.
        let far: Vec<ChunkKey> = self
            .resident
            .keys()
            .copied()
            .filter(|&k| !keep(self, k))
            .collect();
        for key in far {
            self.drop_chunk(key);
        }
        let stale: Vec<(ChunkKey, u32)> = self
            .in_flight
            .iter()
            .map(|(&k, &id)| (k, id))
            .filter(|&(k, _)| !keep(self, k))
            .collect();
        for (key, id) in stale {
            source.cancel(id);
            self.in_flight.remove(&key);
            self.by_id.remove(&id);
        }

        // 3. What is near and missing.
        let mut want: BTreeMap<ChunkKey, bool> = BTreeMap::new();
        let layers: Vec<StreamedLayer> = self.map.streamed().collect();
        for layer in &layers {
            for area in &near {
                self.chunks_under(layer, area, origin, |key| {
                    want.entry(key).or_insert(false);
                });
            }
            for area in &seen {
                self.chunks_under(layer, area, origin, |key| {
                    want.insert(key, true);
                });
            }
        }
        self.failed.retain(|key| want.contains_key(key));
        let mut asks: Vec<(i128, ChunkKey, bool)> = Vec::new();
        for (&key, &urgent) in &want {
            if self.resident.contains_key(&key)
                || self.in_flight.contains_key(&key)
                || self.failed.contains(&key)
            {
                continue;
            }
            asks.push((self.distance(key, &seen, origin), key, urgent));
        }
        asks.sort();
        for (_, key, urgent) in asks {
            let Some((offset, len)) = self.map.chunk_range(key) else {
                continue;
            };
            if len == 0 {
                self.put(key, ChunkCells::Empty);
                continue;
            }
            if self.in_flight.len() >= self.max_requests {
                continue;
            }
            let mut id = self.next_id;
            while self.by_id.contains_key(&id) {
                id = id.wrapping_add(1);
            }
            self.next_id = id.wrapping_add(1);
            source.request(id, offset, len, urgent);
            self.in_flight.insert(key, id);
            self.by_id.insert(id, key);
        }

        // 4. The budget, never at the cost of a wanted chunk.
        if self.resident_bytes > self.budget_bytes {
            let mut spare: Vec<(Reverse<i128>, ChunkKey)> = self
                .resident
                .keys()
                .filter(|k| !want.contains_key(k))
                .map(|&k| (Reverse(self.distance(k, &seen, origin)), k))
                .collect();
            spare.sort();
            for (_, key) in spare {
                if self.resident_bytes <= self.budget_bytes {
                    break;
                }
                self.drop_chunk(key);
            }
        }
        self.over_budget = self.resident_bytes > self.budget_bytes;
        if let Some(charge) = &mut self.charge {
            charge.set(self.resident_bytes);
        }
        self.visible_missing = want
            .iter()
            .filter(|&(k, &urgent)| urgent && !self.resident.contains_key(k))
            .count();
        self.changes.loaded.sort();
        self.changes.dropped.sort();
        self.changes.failed.sort_by_key(|a| a.0);
        &self.changes
    }

    /// The tiles one pass draws, exactly as [`TileMap::visible_sets`](crate::TileMap::visible_sets)
    /// draws the whole map, except that a chunk not resident draws nothing.
    pub fn visible_sets(
        &self,
        sets: &[TileSet],
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        pass: DrawPass,
        above_flag: Option<u32>,
    ) -> Vec<TileDraw> {
        self.map.asset().map.draw_layers_with(
            |layer| {
                sets.get(usize::from(layer.tileset))
                    .map(|set| (layer.tileset, set))
            },
            |index, layer, set, view, at, tick, f| match self.tile_streamed.get(index) {
                Some(Some(streamed)) => self.each_streamed(streamed, set, view, at, tick, f),
                _ => layer.tiles.each_visible(set, view, at, tick, f),
            },
            view,
            origin,
            tick,
            pass,
            above_flag,
        )
    }

    /// [`TileLayer::visible`](crate::TileLayer::visible) over a streamed layer's resident
    /// chunks: row by row, one chunk lookup per row of each chunk.
    fn each_streamed(
        &self,
        layer: &StreamedLayer,
        set: &TileSet,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        f: &mut dyn FnMut(TileDraw, TileId),
    ) {
        let c = self.map.chunk_cells();
        let (tw, th) = (set.tile_width as i32, set.tile_height as i32);
        let (c0, c1, r0, r1) = clipped_range(view, origin, tw, th, layer.width, layer.height);
        for row in r0..r1 {
            let cy = row as u32 / c;
            let dy = row as u32 - cy * c;
            let mut col = c0;
            while col < c1 {
                let cx = col as u32 / c;
                let end = ((cx + 1) * c).min(c1 as u32) as i32;
                let key = ChunkKey {
                    layer: layer.layer,
                    chunk: (cx, cy),
                };
                if let Some(ChunkCells::Tiles { tiles, flips }) = self.resident.get(&key) {
                    let w = layer.chunk_size(c, key.chunk).map_or(0, |s| s.0);
                    for col in col..end {
                        let i = (dy * w + (col as u32 - cx * c)) as usize;
                        let tile = tiles[i];
                        if tile == EMPTY_TILE {
                            continue;
                        }
                        f(
                            TileDraw {
                                col,
                                row,
                                tile: set.frame(tile, tick),
                                x: origin.0 + col * tw - view.x,
                                y: origin.1 + row * th - view.y,
                                set: 0,
                                flip: flips.get(i).copied().unwrap_or(0),
                            },
                            tile,
                        );
                    }
                }
                col = end;
            }
        }
    }

    /// A streamed layer's cell: `None` when the chunk is not resident.
    fn stream_cell<T>(
        &self,
        layer: &StreamedLayer,
        col: u32,
        row: u32,
        read: impl Fn(&ChunkCells, usize) -> T,
    ) -> Option<T> {
        let c = self.map.chunk_cells();
        let key = ChunkKey {
            layer: layer.layer,
            chunk: (col / c, row / c),
        };
        let cells = self.resident.get(&key)?;
        let w = layer.chunk_size(c, key.chunk).map_or(0, |s| s.0);
        Some(read(cells, ((row % c) * w + col % c) as usize))
    }

    /// The tile at `col`, `row` of tile layer `layer` (its index in the map's layers).
    pub fn tile(&self, layer: u16, col: i32, row: i32) -> CellRead<TileId> {
        let Some(map_layer) = self.map.asset().map.layers.get(usize::from(layer)) else {
            return CellRead::Outside;
        };
        let tiles = &map_layer.tiles;
        let (Ok(c), Ok(r)) = (u32::try_from(col), u32::try_from(row)) else {
            return CellRead::Outside;
        };
        if c >= tiles.width || r >= tiles.height {
            return CellRead::Outside;
        }
        match self.tile_streamed.get(usize::from(layer)) {
            Some(Some(streamed)) => self
                .stream_cell(streamed, c, r, ChunkCells::tile)
                .map_or(CellRead::NotResident, CellRead::Cell),
            _ => tiles
                .get(col, row)
                .map_or(CellRead::Outside, CellRead::Cell),
        }
    }

    /// The value at `col`, `row` of value layer `layer` (its index in the map's values).
    pub fn value(&self, layer: u16, col: i32, row: i32) -> CellRead<u8> {
        let Some(values) = self.map.asset().values.get(usize::from(layer)) else {
            return CellRead::Outside;
        };
        let (Ok(c), Ok(r)) = (u32::try_from(col), u32::try_from(row)) else {
            return CellRead::Outside;
        };
        if c >= values.width || r >= values.height {
            return CellRead::Outside;
        }
        match self.map.streamed_layer(LayerRef::Value(layer)) {
            Some(streamed) => self
                .stream_cell(streamed, c, r, ChunkCells::value)
                .map_or(CellRead::NotResident, CellRead::Cell),
            None => values
                .get(col, row)
                .map_or(CellRead::Outside, CellRead::Cell),
        }
    }

    /// True when every chunk of every streamed layer under `area` (pixels, with the ground
    /// layer's corner at `origin`) is resident. A game holds its fixed tick until it is.
    pub fn ready(&self, area: PixelRect, origin: (i32, i32)) -> bool {
        let area = rect(area, 0);
        let mut all = true;
        for layer in self.map.streamed() {
            self.chunks_under(&layer, &area, origin, |key| {
                all &= self.resident.contains_key(&key);
            });
            if !all {
                return false;
            }
        }
        true
    }

    /// The cells `[x0, x1)` by `[y0, y1)` of a `width` by `height` layer that region `key` of
    /// `chunk` cells covers, as offsets into the region and layer cells.
    fn region(
        key: (i32, i32),
        chunk: (u32, u32),
        width: u32,
        height: u32,
    ) -> Option<(i64, i64, [u32; 4])> {
        let x0 = i64::from(key.0) * i64::from(chunk.0);
        let y0 = i64::from(key.1) * i64::from(chunk.1);
        let ax = x0.max(0);
        let bx = (x0 + i64::from(chunk.0)).min(i64::from(width));
        let ay = y0.max(0);
        let by = (y0 + i64::from(chunk.1)).min(i64::from(height));
        (ax < bx && ay < by).then_some((x0, y0, [ax as u32, bx as u32, ay as u32, by as u32]))
    }

    /// True when every chunk of `layer` under the cells `[x0, x1)` by `[y0, y1)` is resident.
    fn cells_resident(&self, layer: &StreamedLayer, cells: [u32; 4]) -> bool {
        let c = self.map.chunk_cells();
        (cells[2] / c..=(cells[3] - 1) / c).all(|cy| {
            (cells[0] / c..=(cells[1] - 1) / c).all(|cx| {
                self.resident.contains_key(&ChunkKey {
                    layer: layer.layer,
                    chunk: (cx, cy),
                })
            })
        })
    }

    /// Fills a grid of `chunk` cells for collision region `key` from the cells of `layer` it
    /// covers (world cell `(c, r)` is layer cell `(c, r)`), each with `cell`; cells off the
    /// layer are `outside`. `None` unless every streamed chunk under it is resident.
    fn region_cells(
        &self,
        streamed: Option<&StreamedLayer>,
        size: (u32, u32),
        key: (i32, i32),
        chunk: (u32, u32),
        outside: u8,
        cell: impl Fn(u32, u32) -> Option<u8>,
    ) -> Option<CellGrid> {
        let mut grid = CellGrid::filled(chunk.0, chunk.1, outside);
        let Some((x0, y0, cells)) = Self::region(key, chunk, size.0, size.1) else {
            return Some(grid);
        };
        if streamed.is_some_and(|s| !self.cells_resident(s, cells)) {
            return None;
        }
        for row in cells[2]..cells[3] {
            for col in cells[0]..cells[1] {
                let v = cell(col, row)?;
                grid.set(
                    (i64::from(col) - x0) as i32,
                    (i64::from(row) - y0) as i32,
                    v,
                );
            }
        }
        Some(grid)
    }

    /// The collision cells of region `key` (a [`RegionLoad`](crate::RegionLoad)'s key) of a
    /// world with `chunk` cells to a chunk, from value layer `layer`: world cell `(c, r)` is
    /// layer cell `(c, r)`, and cells off the layer are `outside`. `None` when the layer does
    /// not exist or a chunk under the region is not resident.
    pub fn value_cells(
        &self,
        layer: u16,
        key: (i32, i32),
        chunk: (u32, u32),
        outside: u8,
    ) -> Option<CellGrid> {
        let values = self.map.asset().values.get(usize::from(layer))?;
        let streamed = self.map.streamed_layer(LayerRef::Value(layer));
        self.region_cells(
            streamed,
            (values.width, values.height),
            key,
            chunk,
            outside,
            |col, row| match streamed {
                Some(s) => self.stream_cell(s, col, row, ChunkCells::value),
                None => values.get(col as i32, row as i32),
            },
        )
    }

    /// As [`value_cells`](Self::value_cells) from tile layer `layer`, each cell
    /// `value(set.flags(tile))` as [`CellGrid::from_layer`] makes it.
    pub fn tile_cells(
        &self,
        layer: u16,
        set: &TileSet,
        key: (i32, i32),
        chunk: (u32, u32),
        outside: u8,
        value: impl Fn(u32) -> u8,
    ) -> Option<CellGrid> {
        let tiles = &self.map.asset().map.layers.get(usize::from(layer))?.tiles;
        let streamed = self
            .tile_streamed
            .get(usize::from(layer))
            .copied()
            .flatten();
        self.region_cells(
            streamed.as_ref(),
            (tiles.width, tiles.height),
            key,
            chunk,
            outside,
            |col, row| {
                let tile = match &streamed {
                    Some(s) => self.stream_cell(s, col, row, ChunkCells::tile)?,
                    None => tiles.get(col as i32, row as i32)?,
                };
                Some(value(set.flags(tile)))
            },
        )
    }

    pub fn stats(&self) -> TileStreamStats {
        TileStreamStats {
            resident_chunks: self.resident.len(),
            resident_bytes: self.resident_bytes,
            budget_bytes: self.budget_bytes,
            in_flight: self.in_flight.len(),
            failed: self.failed.len(),
            visible_missing: self.visible_missing,
            over_budget: self.over_budget,
        }
    }
}
