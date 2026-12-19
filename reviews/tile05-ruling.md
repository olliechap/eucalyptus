# TILE-05 ruling: chunked streamed layers

Decision Maker for Ollie (delegated while he is away), 2026-12-18.

Read at `origin/main`: AGENTS.md; build README rules; build and module specs for tilemaps; `euc_tilemap` (`asset.rs`, `lib.rs`, `stream.rs`, `query.rs`, `collision.rs`); `euc_tilemap_cook` (`cook.rs`, `lib.rs`); `euc_io` (`IoSource`, `IoRequest`, `RequestHandle`, coalescing IO-02, ranged HTTP IO-17); `Content` (holds its `Io` by value, `io()` gives `&Io`); `euc_renderer_vt/src/io.rs` (`VtOpen`, `IoPageSource`: the range-read precedent this copies); world partition's `CellIo` and terrain's TERR-02 kinds; APIPE-49 (a cook output packed as-is). The canvas draws no map: a game hands it quads made from `TileDraw`s, so no renderer change is needed.

1. **Not through world partition.** A 2D game does not run `euc_world`, and a tile chunk is not a cell entity payload. The tilemap streams its own chunks by byte range through `euc_io`, the way virtual textures do. It gets no `CellPayloadKind`.

2. **What chunks.** The chunk size is fixed per map and chosen at cook time: `ChunkOptions { chunk_cells: u16 (16..=256, a power of two, default 32), min_layer_cells: u32 (default 65_536) }`. A chunk is a square of `chunk_cells` cells, in the layer's own cells, with the edge chunks clipped to the layer. These layers chunk:
   - a tile layer with parallax `(1.0, 1.0)` and at least `min_layer_cells` cells;
   - a value layer whose cell size equals the map's tile size and that has at least `min_layer_cells` cells.

   Everything else stays resident in the map's meta: small layers, parallax layers, tile sets, object layers and properties. A layer's offset is kept and applied as when drawing.

3. **Cooked form: one new file, `MTCH` version 1, extension `.tilechunks`, little-endian.** It is not `TileMapAsset` sub-assets: a package has at most 256 levels per asset, and a map can have thousands of chunks. The file has four parts, in order:
   - A 32-byte header: magic `TILE_CHUNKS_MAGIC = *b"MTCH"`, `version: u16` (`TILE_CHUNKS_VERSION = 1`), `chunk_cells: u16`, `meta_len: u32`, `streamed_layers: u32`, `chunk_entries: u32`, and 12 zero bytes.
   - The meta, as RON: the `TileMapAsset` with each streamed layer's `tiles`/`flips` (or `values`) left empty and its width and height kept. Its own `version` is unchanged.
   - The layer table, 16 bytes per streamed layer: `kind: u8` (0 tile, 1 value), `flags: u8` (bit 0: flips stored), `index: u16` (into `map.layers` or `values`), `width: u32`, `height: u32`, `first_entry: u32`.
   - The chunk table, 12 bytes per chunk, row-major per layer: `offset: u64` from the file start and `len: u32`. A `len` of 0 means every cell is empty (`EMPTY_TILE`, or value 0) and no read is made.

   Chunk data follows in table order, so neighbouring chunks sit side by side and IO-02 coalesces them. A tile chunk is its cells as `u16`, then one `u8` per cell for flips when the layer stores them. A value chunk is `u8` per cell. There is no compression of its own: package blocks are zstd already.

   The reader never panics and checks sizes before it allocates. It refuses a newer version, a chunk size outside the rules, a table whose counts do not match the layers' sizes, a `len` that is neither 0 nor the chunk's exact size, and offsets that overflow, overlap or run past the end. The meta is checked as `TileMapAsset::validate` checks it, with each streamed layer's cell count taken from the table. Import limits are unchanged: 16 M cells a layer, 64 M a map.

4. **Writer and cook.** All in `euc_tilemap/src/chunked.rs` (new):
   ```rust
   pub fn write_chunked(asset: &TileMapAsset, options: &ChunkOptions) -> Result<Vec<u8>, TilemapError>;
   pub struct ChunkedMap { /* meta asset, layer table, chunk table */ }
   impl ChunkedMap {
       pub const HEADER_BYTES: usize = 32;
       pub fn prefix_len(header: &[u8]) -> Result<u64, TilemapError>; // header + meta + tables
       pub fn decode(prefix: &[u8]) -> Result<Self, TilemapError>;
       pub fn asset(&self) -> &TileMapAsset;  pub fn chunk_cells(&self) -> u32;
       pub fn streamed(&self) -> impl Iterator<Item = StreamedLayer> + '_;
       pub fn chunk_range(&self, key: ChunkKey) -> Option<(u64, u32)>;
       pub fn load_whole(bytes: &[u8]) -> Result<TileMapAsset, TilemapError>; // every chunk filled in
   }
   pub enum LayerRef { Tile(u16), Value(u16) }
   pub struct ChunkKey { pub layer: LayerRef, pub chunk: (u32, u32) } // Ord: layer, then row, then column
   ```
   In `euc_tilemap_cook`, `MapCooker::cook_chunked(path, level, options, chunks: &ChunkOptions, read) -> Result<CookedMap, ImportError>` and `double_cook_chunked` run a new step, `CHUNKS_STEP = "euc.tilemap.chunks"` at `CHUNKS_STEP_VERSION = 1`, through `euc_ddc`. It is keyed on the import's inputs plus a `chunks` input (the options as RON), and runs the import, then `write_chunked`. `CookedMap.bytes` is the `.tilechunks` file, which the game writes beside its other content. The same inputs give the same bytes.

   In `euc_asset_pipeline`, add a format row as APIPE-49 did for `.voxbaked`: `AssetFormat::TileChunks` (`.tilechunks`, a data kind, not imported), type `euc_asset_db::types::TILE_CHUNKS = "euc.tilemap.chunks"`, packed as written. A package then carries the file, with its path in the path table, so `IoSource::Path { offset, len }` reads a range of it from the folder, the package or HTTP (IO-17) alike.

5. **Reading through `euc_io`.** `euc_tilemap` gains a direct dependency on `euc_io`. That is L3 to L1, so no `layers.ron` edge is needed, but the spec's "Depends on" must be updated.
   ```rust
   pub trait ChunkSource {               // nothing blocks
       fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool);
       fn cancel(&mut self, id: u32);
       fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>); // done in id order
   }
   pub struct IoChunkReads { /* path, BTreeMap<u32, RequestHandle> */ }
   impl IoChunkReads { pub fn new(path: impl Into<String>) -> Self;
       pub fn with<'a>(&'a mut self, io: &'a Io) -> IoChunks<'a>; } // IoChunks: ChunkSource
   pub struct MemoryChunkSource { /* Arc<[u8]>, polls of delay per read, seeded */ } // tests, maps held whole
   pub struct ChunkedMapOpen { /* header, then prefix: two range reads */ }
   impl ChunkedMapOpen { pub fn start(io: &Io, path: &str) -> Self;
       pub fn poll(&mut self, io: &Io) -> Option<Result<ChunkedMap, TilemapError>>; }
   impl ChunkedMap { pub fn open(io: &Io, path: &str) -> Result<Self, TilemapError>; } // waits; load time only
   ```
   `IoChunkReads` holds no `Io`, because `Content` owns its `Io` by value. A game passes `content.io()` each frame. Each read is an `IoSource::Path` range with `StreamCategory::World`, tag `TILE_CHUNK_TAG = "tile.chunk"` and `Deadline::Asap`, at `Visible` when urgent and `Near` otherwise. `Pending` over HTTP is simply still in flight.

6. **The runtime type, `StreamedTileMap`** (`euc_tilemap/src/tile_stream.rs`, new):
   ```rust
   pub struct StreamMargins { pub load_px: u32, pub unload_px: u32 }      // unload >= load
   pub enum CellRead<T> { Cell(T), NotResident, Outside }
   pub struct TileStreamChanges { pub loaded: Vec<ChunkKey>, pub dropped: Vec<ChunkKey>,
                                  pub failed: Vec<(ChunkKey, String)> }  // each in key order
   impl StreamedTileMap {
       pub fn new(map: ChunkedMap, margins: StreamMargins) -> Result<Self, TilemapError>;
       pub fn map(&self) -> &ChunkedMap;
       pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool;
       pub fn update(&mut self, views: &[PixelRect], origin: (i32, i32),
                     source: &mut dyn ChunkSource) -> &TileStreamChanges;
       pub fn visible_sets(&self, sets: &[TileSet], view: PixelRect, origin: (i32, i32), tick: u64,
                           pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
       pub fn tile(&self, layer: u16, col: i32, row: i32) -> CellRead<TileId>;
       pub fn value(&self, layer: u16, col: i32, row: i32) -> CellRead<u8>;
       pub fn ready(&self, area: PixelRect, origin: (i32, i32)) -> bool;
       pub fn value_cells(&self, layer: u16, key: (i32, i32), chunk: (u32, u32), outside: u8) -> Option<CellGrid>;
       pub fn tile_cells(&self, layer: u16, set: &TileSet, key: (i32, i32), chunk: (u32, u32),
                         outside: u8, value: impl Fn(u32) -> u8) -> Option<CellGrid>;
       pub fn stats(&self) -> TileStreamStats; // resident chunks and bytes, budget, in flight,
                                               // failed, visible chunks missing, over_budget
   }
   ```
   `update`, in order: 1. Poll the source and decode what arrived. A wrong length is a failure. 2. Drop every chunk, and cancel every read, that lies wholly outside all views grown by `unload_px`. 3. Request the chunks inside any view grown by `load_px` that are neither resident nor in flight. Nearest first, by integer squared pixel distance from a chunk's centre to the nearest view's centre, with ties in key order. A chunk inside a view is urgent. At most `tile.stream_max_requests` reads are in flight at once. 4. While resident bytes exceed `tile.stream_budget_mb`, drop the farthest chunk outside every load area.

   A chunk inside a load area is never evicted. If those chunks alone exceed the budget, `over_budget` is set and they stay: drawing correctly comes first, and the size of the views is the game's choice. A failed chunk is listed once and not asked for again until it has left the load areas. Chunk rectangles are `origin + layer.offset + chunk × chunk_cells × tile size`, in integer pixels. Streamed layers have no parallax, by rule 2.

   **A partly resident map.** A missing chunk draws nothing and reads `NotResident`; a cell off the layer reads `Outside`. Resident layers and chunks draw exactly as `TileMap::visible_sets`: factor `draw_layers` so both types share one per-layer loop, `TileMap`'s output unchanged bit for bit. `StreamedTileMap` is read-only in this WP.

   **Collision.** Collision is fed from the same chunks inside TILE-15's `load` callback:
   ```rust
   if let Some(g) = map.value_cells(layer, load.key(), load.world().chunk_cells(), outside) {
       load.set_cells(g)?;
   }
   ```
   World cell `(c, r)` is layer cell `(c, r)`. The rectangle may span several tile chunks. It returns `None` unless every chunk under the rectangle is resident.

7. **Determinism.** Load timing may change only what is drawn. Drawing is presentation, and a missing chunk drawn empty for a frame is allowed. The simulation must never see a chunk missing because of IO timing:
   - Before each fixed tick, the game checks `ready(area)` for the area its `StreamedRegions` can load on that tick (its load radius plus the tick's largest move, converted to pixels). The game passes that area to `update` as one of the views.
   - While `ready` is false, the game holds the tick (a hitch) and does not run it. Every `load` callback then finds its chunks.
   - A `load` that finds `None` is the game's bug: the region reads as the world's `outside` value, which fails closed (module rule 4), but replays diverge. The guide page says so.

   Bytes are cooked deterministically, so a region's cells are the same on every machine whenever they arrive. All bookkeeping uses `BTreeMap` or `BTreeSet` and integer distances. The test in point 10 proves timing independence.

8. **Settings** (in `tilemap.settings.ron`, section "Streaming", scope Game, phase 5; both read by `StreamedTileMap::apply_setting`, so both `live: true` in this WP): `tile.stream_budget_mb` (Int 1 to 4096, default 32, unit "MB") and `tile.stream_max_requests` (Int 1 to 256, default 16, unit "reads"). Margins are constructor data, not settings: they follow the game's camera and speed. Chunk size is cook data, in `ChunkOptions`.

9. **Docs.** Module spec: a "Built (chunked streamed layers, TILE-05)" paragraph in Implementation status, What to build item 6 marked Built, the Public API sketch, Depends on `euc_math`, `euc_io`, and the budget row from point 10. `progress.md` row 14a and the Tilemaps milestone row; the format row in the asset-pipeline spec; `docs/what-to-use.md`; a `docs/guide/` page "stream a large 2D map" and a `make-a-game` step that says to hold the tick on `ready`.

10. **Tests.**
    - `euc_tilemap` `chunked_tests.rs`: `chunked_map_round_trips_to_the_asset` (`load_whole` equals the source for chunk sizes 16, 32 and 256, layers not a multiple of the chunk size, flips, empty chunks); `writing_is_deterministic_and_empty_chunks_take_no_bytes`; `small_and_parallax_layers_stay_in_the_meta`; `the_prefix_reads_in_two_steps`; `newer_versions_are_refused`; `hostile_headers_and_tables_are_refused` (seeded mutations, never a panic); a fuzz target in `tests/fuzz.rs`.
    - `euc_tilemap` `tile_stream_tests.rs`: `streamed_draw_equals_the_whole_map_when_resident` (seeded views, both passes, an above flag, animation, offsets); `missing_chunks_draw_nothing_and_read_not_resident`; `loads_go_nearest_first_within_max_requests`; `chunks_past_the_unload_margin_drop_and_their_reads_cancel`; `the_budget_evicts_the_farthest_unwanted_chunk_and_never_a_wanted_one`; `failed_reads_are_reported_and_retried_after_leaving`; `ready_holds_until_every_chunk_under_the_area_is_resident`; `streamed_settings_apply`; `io_chunk_reads_read_ranges_through_euc_io` (a `MemoryMount` and a `DirMount`); `a_walk_is_the_same_whatever_the_load_timing` (`StreamedRegions` fed by `value_cells` under the hold rule, `MemoryChunkSource` at 0 delay and under two seeded delay scripts: every tick's `move_circle` result and the final collision world equal bit for bit, and equal to a world built from the whole map).
    - `euc_tilemap_cook` `tests/cook.rs`: `chunked_cook_is_cached_and_double_cooks`, `chunked_cook_equals_import_then_write_chunked`. `euc_asset_pipeline`: `a_package_carries_tile_chunks` (a range read from the package equals that range of the file).
    - Budget: `tests/bench_streamed_draw.rs`, `bench_streamed_draw_1080p`. It times `update` (no changes) plus both `visible_sets` passes for a 1920 × 1080 view of 16 px tiles, on a fully resident map of 4 streamed layers of 1024 × 1024 cells in 32-cell chunks. Target ≤ 1 ms, hard limit 4 ms. The row goes in the module spec's Performance budgets and in `verify/baselines/reference/euc_tilemap.json`.

11. **Done when.** `cargo test -p euc_tilemap -p euc_tilemap_cook -p euc_gameplay_topdown -p euc_iso`; `cargo test -p euc_asset_pipeline a_package_carries_tile_chunks`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`. **Review.** Check that `TileMap`'s draw output is unchanged and that no simulation path reads a chunk without the `ready` hold. Check that the reader refuses before it allocates and that no query allocates per cell beyond its output.

12. **Left out, to file as follow-ups** (the rest fits one L PR):
    - **TILE-16 (S):** the `tilemap_*` tools read `.tilechunks` maps (`tilemap_info`, `tilemap_read`). Paint stays on `.tilemap.ron`.
    - **TILE-17 (M):** edits to streamed layers at run time. A dirty chunk is pinned or saved as a delta and survives eviction. Until then, `StreamedTileMap` is read-only.
    - **TILE-18 (M):** maps beyond the import limits. Tiled `.world` files and LDtk multi-level worlds are assembled into one chunk file, with streamed layers allowed past `MAX_LAYER_CELLS`.
    - **TILE-19 (S):** resident chunk bytes are charged to `ResidencyManager` (`StreamCategory::World`), so the IO overlay and `io_residency` show them. Chunks are laid out in Morton order if a measurement shows row-major costs reads.
    - **An `eucalyptus-cook` subcommand that calls `MapCooker`**, still missing since TILE-03, filed with TILE-18.
