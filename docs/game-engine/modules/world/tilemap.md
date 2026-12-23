# Tilemaps (`euc_tilemap`)

| | |
|---|---|
| Created | 2026-10-19 |
| Author | Claude Opus 5.5 |
| Last updated | 2026-12-23 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `euc_tilemap`; `euc_tilemap_cook` (its cook side: Tiled and LDtk import) |
| Depends on | `euc_math`, `euc_io` (chunked maps read by byte range, TILE-05), `euc_asset_db` (the `AssetId` a streamed map is charged under, TILE-19); `euc_tilemap_cook` also on `euc_ddc`, `euc_compress` and, for its cook command only, `euc_asset_pipeline`, `euc_asset_db` and `euc_io` (TILE-18) |
| Used by | 2D games, through the [renderer](../rendering/renderer.md)'s pixel canvas (data, not a crate edge); the [gameplay framework](../gameplay/gameplay-framework.md)'s `euc_gameplay_topdown` (a crate edge: its collision grid); the [iso](../rendering/iso.md) module's `euc_iso` (a crate edge, peer: it draws `ExploreMask`); the first was a 2D game in its own repository |
| Phase first needed | P1 (v1: 2D games), v2 when a 2D game needs streamed maps |
| Status | Design |

## Implementation status

**Done.** v1 is built in `euc_tilemap`. `TileSet` cuts an image into equal tiles, gives each tile flags the game defines, and lists `TileAnimation`s (a tile drawn as a cycle of other tiles); it is a versioned RON asset that `validate` checks on load. `Metatiles` group tiles into larger stamps (the 2x2 or 4x4 blocks many 2D games store maps in). `TileLayer` is a rectangle of tiles, built directly or by `from_metatiles`, with `get` and `set`. `TilePattern` repeats a small grid forever, for the border around a map; `Metatiles::pattern` makes one from a block. `TileLayer::visible` and `TilePattern::visible` list the tiles a pixel rectangle sees, with animation applied and their pixel positions, and `TileSet::source_rect` says where each tile is in the image, so a game hands them to the renderer's canvas. A 2D game drew every one of its maps, their connected neighbours and their borders with it. `TileMap` holds named `MapLayer`s kept in draw order (stable for equal orders), each with its own parallax, and `TileMap::visible` lists one `DrawPass`: layers below order 0 and unflagged tiles draw below sprites, layers above 0 and tiles carrying the game's above flag on any layer draw above them (TILE-01, done). `tile.animate` is read: off, every animated tile draws its first frame.

**Done (collision grid, TILE-06, done).** `collision.rs` holds kinematic queries over cell grids. `CellClass` says what a cell value means (solid, blocks rays, speed multiplier, path cost), and `CellClasses` is the game's table of the 256 values: every value starts `SOLID`, so an unknown value fails closed, and it serialises as a map of only the values that differ. `CellGrid` is a rectangle of values, filled, read from one channel of RGBA8 (`from_channel`, for a data image the asset pipeline cooks exactly) or from a tile layer's flags through the game's function (`from_layer`). `CollisionWorld` keeps grids as chunks in a `BTreeMap` keyed by chunk coordinate, in world metres (x right, y down), with cells of missing chunks reading as the world's `outside` value, beside oriented-box `Blocker`s in generation-checked slots whose axes are made once with `euc_math::det`. It answers `cell_at`, `cell_center`, `value`, `class_at`, `path_cost` (none under a blocker's box), `raycast` (grid DDA over cells that block rays plus ray-versus-box, nearest hit with the crossed face's normal; a ray through the exact corner of four cells stops if either cell beside the corner blocks, so sight is the same both ways), `line_of_sight`, and `move_circle`, which moves in sub-steps of at most half the radius (at most 64; a longer step is clamped, reported blocked and asserted in debug builds; the radius is clamped to 64 cells), x then y, pushing out of the deepest contact among solid cells and blockers first, along the least penetration, and undoing an axis step it cannot resolve. So a circle slides along walls at the same speed in every direction (a neighbouring cell's corner at a seam never pushes it sideways), never squeezes into a gap narrower than itself, and never passes through a one-cell wall. A blocker's negative half-extents are its size. A value that is not finite asserts in debug builds; in release a bad angle alone gives the square covering every rotation, and a bad centre or size leaves the blocker inert (it blocks nothing, since no box is a closed answer to it). Queries use only + − × ÷ and `sqrt`, iterate in a fixed order and do not allocate. What a pawn does on contact is the gameplay framework's.

**Done (blocker index, TILE-07, done).** `CollisionWorld` keeps an index of blocker slots in square buckets of `INDEX_BUCKET_CELLS` (8) cells, independent of the collision chunks so a map loaded as one chunk is indexed as finely as a streamed one. `add_blocker`, `remove_blocker` and the new `move_blocker` (which keeps the id) list a blocker in every bucket its bounds cover, padded by 1% of a cell; one covering more than 256 buckets goes in a list every query tests. `path_cost` looks in one bucket, `move_circle`'s contacts in the buckets the circle's bounds cover (each blocker taken once), and `raycast` walks the buckets along the ray, clipped to the indexed area, until a bucket starts past the nearest hit. Equal depths or distances go to the lower slot, so every result is the same as testing every blocker in slot order, as a seeded comparison against that scan checks. Queries still do not allocate; `path_cost` on every cell of a 128 × 128 map with 500 blockers is benched (Performance budgets).

**Done (exploration masks, TILE-08, done).** `ExploreMask` (`explore.rs`) is a chunked grid of 0..=255 seen values in world metres. Its cell size is chosen per mask, its chunks are square, and a chunk is made when a reveal first reaches it. `reveal_circle(center, radius, falloff)` gives 255 within `radius - falloff`, falling linearly to 0 at the radius, and only ever raises values. A reveal visits about (2 × radius / cell size)² cells, so a radius over `MAX_REVEAL_RADIUS_CELLS` (1024 cells) changes nothing. `reveal_visible` does the same, limited to cells a `CollisionWorld` lets the centre see: a cell counts when the line to its point nearest the centre is clear, so a wall's face is revealed and the ground behind it is not. `value` and `value_at` read the mask. `mark` and `changed_since` list the chunks written after a mark (`ExploreMark::START` lists them all), and `chunk_values` hands a chunk to a renderer. `snapshot` gives a serde `ExploreSnapshot` for saves, and `restore` checks it. The mask is data only; drawing it is the game's job.

**Done (body queries, TILE-09, done; TILE-10, done).** `query.rs` asks about the game's moving bodies, a `Body { id, pos, radius }` slice it builds each tick: `overlap_circle`, `overlap_arc` against a `Sector` (origin, facing, half angle, radius; edges made once with `euc_math::det`, then only `+ − × ÷` and `sqrt`), `CollisionWorld::overlap_arc_visible` (line of sight from the arc's origin), and `CollisionWorld::raycast_bodies`, the first body a ray passes within its radius plus a pad of, before the first wall, skipping the shooter. Results are in slice order; ties go to the earlier body.

**Done (draw-in, ragged edges and chunk windows, TILE-11 and TILE-12, done).** `ExploreMask::set_draw_in(Some(rate))` makes reveals raise targets that shown values rise toward through `advance(dt)`, with fractions carried; `set_edge_noise` moves reveal distances by world-space value noise so the rim is ragged. `take_chunk` and `insert_chunk` move a chunk out of the mask and back, keeping reveals made meanwhile. `StreamedGrid` (`stream.rs`) lists the square regions to load within one radius (nearest first) and unload beyond a larger one, for endless maps whose regions the game generates and adds with `CollisionWorld::insert_chunk`.

**Built (scoped blockers and streamed regions, TILE-14 and TILE-15, done).** A blocker may
belong to a `BlockerScope`: `Chunk(key)`, removed with that chunk by `remove_chunk` whether or not
its cells are loaded, or `Group(n)`, a set the game numbers. `add_blocker_in` and
`add_convex_in` add one; `remove_scope` removes a scope's blockers in one call;
`set_scope_enabled(scope, false)` masks them (they leave the index, keeping their ids and shapes,
and blockers added to a masked scope start masked); `blocker_scope` and `scope_len` read it.
Unscoped blockers work as before. `StreamedRegions` (`stream.rs`) drives a `StreamedGrid` whose
regions are a collision world's square chunks: `update(world, center, load, unload)` removes each
far region's chunk and scoped blockers, then calls `unload(key)`, and calls `load` with a
`RegionLoad` (`set_cells`, `add_blocker` and `add_convex` scoped to the chunk, `contains` so a
prop drawn past the edge gets no blocker) for each near one; `unload_all` drops every region.
`CollisionWorld` gains `cell_size`, `chunk_cells` and `has_chunk`. Tests in `scope_tests.rs`.

**Built (object layers, TILE-02, done).** `TileMap::objects` holds `ObjectLayer`s (named, ordered like tile layers) of `MapObject`s: an id unique across the map, a name, the game's kind, an anchor in map pixels, a rotation (radians from +x toward +y about the anchor) and an `ObjectShape` (`Point`, `Rect`, `Polygon`; non-exhaustive), with `properties` of `PropertyValue`s (bool, int, float, text, another object's id). Placement follows Tiled: a rectangle extends right and down from its anchor, a polygon's points are offsets from it. Lookups by id, name and kind; `next_object_id`; `contains` (even-odd, edges inside, in the object's own frame), `outline` and `bounds`; `ObjectLayer::objects_at`. `TileMap::validate` checks every object (finite values, simple polygons of non-zero area, no solid points or flat solid rectangles) and that ids are unique. Objects marked `solid` become blockers through `TileMap::add_solids(world, ObjectPlacement)`, all or nothing: a rectangle as one oriented box, a polygon as convex pieces (`convex_pieces`: ear clipping and Hertel–Mehlhorn merging, pieces of at most 8 points, polygons of at most 256), returned as `ObjectBlockers` by object id so one object's blockers can be removed together. `CollisionWorld` takes convex polygons (`ConvexBlocker`, `add_convex`, `move_convex`) beside its boxes, in the same slots, index and tie rules; a world of boxes only gives the same results as before. `blocks_rays` false makes a solid that sight passes through. Maps saved without objects read back.

**Built (Tiled and LDtk import, TILE-03, done).** `euc_tilemap_cook` (L3, the module's cook side; peer edge to `euc_tilemap`) imports a Tiled map (`.tmx` or `.tmj`, with `.tsx` or `.tsj` tile sets) or one level of an LDtk project (`.ldtk`, with its `.ldtkl` file) into a `TileMapAsset`, the cooked map `euc_tilemap` reads alone: its grid, `TileSet`s, `TileMap`, `ValueLayer`s (LDtk IntGrid, with `to_cell_grid`) and properties, as versioned RON. `MapCooker` runs the import as the cook step `euc.tilemap.import` through `euc_ddc`, keyed on the map, its other files, the level and the options, so it is cached and double-cooked like terrain's steps; the asset pipeline (L1) cannot see these types. To hold what the formats carry, `euc_tilemap` gained an empty cell (`EMPTY_TILE`), per-cell flips (`FLIP_X`, `FLIP_Y`, `FLIP_DIAGONAL`, reported on `TileDraw::flip`), a tile set's margin and spacing, several tile sets per map (`MapLayer::tileset`, `TileMap::visible_sets`, `TileDraw::set`), layer offsets, hidden layers, layer properties, and ellipse, polyline and tile objects; each has a serde default, so maps and tile sets saved before read back and draw the same. The engine names no class and reads no property: the game's `ImportOptions` say which marks (a class, an LDtk identifier, tag or enum tag, a layer name, or a bool property set true) give tile flags, make objects solid or see-through and put layers above sprites, and the tick rate animation durations become. A layer using several tile sets becomes one layer per set; LDtk cells stacking several tiles become one layer per depth; Tiled groups flatten (names joined by `/`, offsets added, parallax multiplied); endless Tiled maps keep their chunk bounds as layer offsets; tile data reads as CSV, XML, base64, zlib, gzip (inflate through `miniz_oxide`) or zstd (through `euc_compress`). Files are parsed by hand (a small XML reader; JSON through `serde_json`), sizes are checked before allocation, and seeded mutation runs check no input panics. A Tiled tile set of more tiles than a `TileId` names is refused before its flag table is reserved, as LDtk's already was (TERR-30, done).

**Built (agent surface, TILE-04, engine side).** `euc_tilemap`'s `tools` feature holds `TilemapSurface` (`agent_surface.rs`), which `euc_engine_mcp` registers: `tilemap_list`, `tilemap_info`, `tilemap_read`, `tilemap_paint` and `tilemap_validate` over the project's cooked maps, a `TileMapAsset` saved as RON in a `.tilemap.ron` file under the project root and named by its path from the root (the tools' convention; `tilemap_list` searches `content/`). Every call reads the file again. `tilemap_read` returns a rectangle of a tile layer (tile ids, `null` for empty, and flips when any is flipped) or of a value layer, at most 4,096 cells, clipped to the layer. `tilemap_paint` (`asset.write`) paints cells one by one or as a rectangle fill, at most 65,536 a call, on a tile layer (a tile id or `null`, with a flip) or a value layer (0 to 255), checks the whole map with `TileMapAsset::validate` and writes it through a temporary file only when it passes; it returns the changed cells as they were, so painting them back undoes it, and `dry_run` checks without writing. Paths stay under the root (no `..`, no absolute path, no link out), and a file over 64 MiB is not read. A map is read only from a regular file, opened once without following a link or waiting on a FIFO, with its size checked on the open handle, and the temporary file is created new without following a link, so a FIFO or a planted link cannot hang a tool or redirect a write (TILE-13, done). The contract test checks every tool's examples against its schema. The world editor's tile paint tool is the studio's.

**Built (chunked streamed layers, TILE-05, review).** A map larger than memory is cooked as a chunked map (ruling `reviews/tile05-ruling.md`). `write_chunked(asset, ChunkOptions)` writes `MTCH` version 1 (`.tilechunks`, little-endian): a 32-byte header, the meta (the `TileMapAsset` as RON with each streamed layer's cells left out and its size kept), a 16-byte entry per streamed layer and a 12-byte entry (offset, length) per chunk, then the chunks in table order. The chunk size is fixed per map at cook time (16 to 256 cells, a power of two, default 32); tile layers with no parallax and value layers whose cells are the map's tiles stream when they hold at least `min_layer_cells` (default 65,536) cells, and everything else (small and parallax layers, tile sets, objects, properties) stays in the meta. A chunk whose cells are all empty takes no bytes and no read. `ChunkedMap` reads the header and then the prefix (`prefix_len`, `decode`), checking every size before it allocates and refusing what does not match (newer versions, chunk sizes outside the rules, tables that disagree with the layers or the meta, lengths other than 0 or the chunk's, offsets that overflow, overlap or run past the file, tiles past their set); `chunk_range` says where a chunk is and `load_whole` fills every chunk in for tools and small maps. `IoChunkReads` reads chunks as `IoSource::Path` ranges through `euc_io` (`StreamCategory::World`, tag `tile.chunk`), so a folder, a package (the asset pipeline packs `.tilechunks` as it is) and HTTP all serve them; `ChunkedMapOpen` opens a map without waiting and `ChunkedMap::open` waits at load time; `MemoryChunkSource` serves a file held in memory, with seeded delays for tests. `StreamedTileMap::update(views, origin, source)` takes the reads that finished, drops chunks wholly beyond every view grown by the unload margin and cancels their reads, asks for the missing chunks within the load margin nearest first (those inside a view urgent, at most `tile.stream_max_requests` in flight), and evicts the farthest chunks outside every load area while over `tile.stream_budget_mb`, never a chunk a load area wants (`over_budget` says when those alone exceed it); a failed read is reported once and asked for again only after its chunk leaves the load areas. Resident chunks draw exactly as `TileMap::visible_sets` draws them (the two share one per-layer loop) and a missing chunk draws nothing; `tile` and `value` read `NotResident` or `Outside` where there is no cell. Collision comes from the same chunks: `value_cells` and `tile_cells` fill a TILE-15 region's `CellGrid` (world cell `(c, r)` is layer cell `(c, r)`), or give `None` unless every chunk under it is resident. A game keeps the simulation independent of load timing by holding its fixed tick until `ready(area)` covers the regions the tick can load; a walk then gives the same `move_circle` results bit for bit at any load timing as from the whole map. In `euc_tilemap_cook`, `MapCooker::cook_chunked` is the cached, double-cooked step `euc.tilemap.chunks`. A game edits streamed cells at run time (TILE-17, below).

**Built (the tools read chunked maps, TILE-16, review).** `tilemap_list`, `tilemap_info`, `tilemap_read` and `tilemap_validate` take `.tilechunks` maps beside `.tilemap.ron` ones, without holding one whole. A chunked map is opened as TILE-13 opens a map (one handle, a regular file, no link followed) and read in the format's two steps; a length the file cannot back is refused before it is allocated, and a file that ends before its last chunk is refused. The listing says how many layers stream; the description comes from the meta and tables, giving each streamed layer's chunks, how many hold cells and their bytes in place of its filled cells; a read decodes only the chunks under its rectangle and returns what the whole map would; validation checks every chunk, one at a time. `tilemap_paint` refuses a chunked map, which is cook output: paint its `.tilemap.ron` source and cook it again.

**Built (streamed chunks in the IO residency, TILE-19, review).** `StreamedTileMap::charge_to(residency, id)` counts a streamed map's resident chunk bytes in an IO service's `ResidencyManager`, so the IO overlay and `io_residency` show them: one pinned asset under the caller's id in `StreamCategory::World`, updated by each `update` that changes the bytes and forgotten when the map drops or is charged elsewhere. The map stays the only one that drops its chunks (its margins and `tile.stream_budget_mb`); the residency never evicts them, even past its budget or under memory pressure, though the bytes count against the category and can push out other world assets that nothing holds. Chunks stay row by row in the file: counted through `euc_io`'s read merging (`tests/chunk_layout_reads.rs`, table in the build spec), that costs fewer device reads than Morton order until a layer's row of chunks passes `io.coalesce_gap_kb` (about 4,096 cells across at the defaults, 2,700 with flips).

**Built (edits to streamed layers, TILE-17, review).** `StreamedTileMap::set_tile` and `set_value` edit a streamed layer's cells at run time. An edit is kept as a delta beside the chunks, by cell, and read over the cooked cell by the draw, `tile`, `value`, `value_cells` and `tile_cells` alike, so it survives its chunk being dropped and shows again when the chunk is read back. A chunk not resident takes edits too: they are kept, and the cell still draws nothing and reads `NotResident` until the chunk is in. Whether an edit is taken depends only on the map and the edits before it, never on load timing: it is refused, with nothing changed, off a streamed layer, for a tile past the layer's set or a flip above 7, and when a cell not edited before would take the edits past `tile.stream_edits_mb` (16 bytes a cell and 128 a chunk with one). Edits are never evicted, are outside `tile.stream_budget_mb`, and are added to what `charge_to` counts. `save_edits` gives them as `TileEdits` (serde, by layer cell, so another chunk size takes them) and `restore_edits` replaces the map's edits with a save's, all or nothing. A collision region laid out before an edit takes it through the new `CollisionWorld::set_cell`. A walk whose map changes as it goes gives the same `move_circle` results bit for bit at any load timing as over the edited whole map.

**Built (edits to layers that do not stream, TILE-20, review).** `set_tile` and `set_value` take every tile and value layer of a chunked map: the small and parallax layers held whole in the meta too, by the same rules, under the same `tile.stream_edits_mb` and in the same `TileEdits` save. Their cells are always there, so an edit shows at once and they never read `NotResident`. `StreamedTileMap::map` still gives their cooked cells; `tile` and `value` give the edited ones. `reset_cell(layer, col, row)` makes one cell of any layer the cooked one again and gives back what its edit counted for. A save needs only that each layer it names exists at the same size, so TILE-17's saves restore, and so do those whose layer has since stopped or started streaming.

**Built (worlds of maps, TILE-18, review).** `euc_tilemap_cook::assemble_world` joins every map of a Tiled `.world` file, or every level of an LDtk world, into one `.tilechunks` file; `MapCooker::cook_world` runs it as the cook step `euc.tilemap.world`. Layers with the same name, tile set, order, offset within a cell, hidden flag and properties join, keeping each map's own layer order; equal tile sets merge; a parallax layer stays its map's own; LDtk levels at another `worldDepth` keep their own layers. Objects move to their map's place and are renumbered across the world, references included, and the object layer `world_maps` lists each map as a rectangle with its properties, its own `x` and `y` properties saying which world pixel the joined map's corner is. Two maps filling the same cell of the same layer is an error, as are maps of different grids and `.world` file-name patterns. A streamed layer may hold 1 G cells and a map's streamed layers 4 G (`MAX_STREAMED_LAYER_CELLS`, `MAX_STREAMED_MAP_CELLS`), while each source map, and anything held whole (`load_whole`), keeps the import's 16 M a layer; `write_chunked_from` writes a map from cells given a chunk at a time. `MTCH` stays version 1, so a build from before this refuses a larger file with an error. `eucalyptus-cook tilemap import` and `tilemap chunks` cook a map, a level or a world from the command line through the project's cook cache. Recounted at up to 32,768 cells across, no read arrives late at a 12 px a frame camera on a simulated hard disk, SSD or network, so chunks stay row by row (tables in the build spec).

**Still to do.** Autotiling rules (LDtk's computed auto-layer tiles import; its rules and Tiled's Wang sets do not), Tiled object templates and image-collection tile sets, collision shapes per tile beyond cell classes and blockers, `.world` file-name patterns, object tools on the agent surface (the `tilemap_*` tools read object layers' names and counts but do not edit objects), and a tile painting tool in the world editor (the studio's).

## Purpose and scope

Tilemaps are the world format of 2D games: a grid of small images from one sheet, often grouped into larger blocks, with a few flags per tile that say what the player can do there. This module owns that data and the questions games ask of it (what is at this cell, what does this view see). It also owns cell grids and kinematic queries against them: cell classes the game defines, chunked grids from an image channel or a tile layer, oriented-box blockers, and `class_at`, `path_cost`, `raycast`, `line_of_sight` and `move_circle`. It draws nothing, and what a pawn does on contact is not its concern.

**In scope**

- Tilesets: tile size, sheet layout, per-tile flags, tile animations.
- Metatiles (blocks): groups of tiles used as one map unit.
- Layers: rectangles of tiles, built from tiles or metatiles, read and written by cell.
- Patterns: infinitely repeating grids for borders and backgrounds.
- Visibility: the tiles a pixel rectangle overlaps, with positions and animation frames, for any drawer.
- Collision grids: cell values from an image channel or a tile layer, their meaning from the game's class table, in chunks, beside oriented-box blockers; circle moves that slide, raycasts, line of sight, speed and path cost queries.

**Out of scope (owned elsewhere)**

- Drawing: the [renderer](../rendering/renderer.md)'s pixel canvas draws the quads a game builds from `TileDraw`s.
- Grid movement and collision response (speeds, facing, what a pawn does on contact): the [gameplay framework](../gameplay/gameplay-framework.md)'s genre crates.
- Rigid-body 2D physics: not in scope; a rigid-body 2D module would be a separate decision that consumes these grids.
- The asset pipeline's own importers and cache: [asset pipeline](../assets/asset-pipeline.md). Tiled and LDtk maps are imported by this module's cook crate, `euc_tilemap_cook`, as a step through its derived-data cache, because the pipeline (L1) cannot see these types.
- Streaming large worlds: [world partition](world-partition.md), for 3D worlds. A 2D map streams its own chunks through `euc_io` (TILE-05), not through world partition.

## What to build

1. `TileSet` with flags and animations, versioned RON, validated on load. Built.
2. `Metatiles` and `TileLayer::from_metatiles`. Built.
3. `TileLayer` and `TilePattern` visibility queries. Built.
4. Multi-layer maps with draw order and parallax; object layers, solid ones fed to the collision world as blockers. Built (TILE-01, done; TILE-02, done).
5. Tiled and LDtk import into these types, as this module's cook step (`euc_tilemap_cook`). Built (TILE-03, done). Whole Tiled and LDtk worlds joined into one chunked map, and the `eucalyptus-cook tilemap` commands (TILE-18, review).
6. A chunked layer for streamed maps (v2). Built (TILE-05, review): `.tilechunks` maps, `StreamedTileMap`, `MapCooker::cook_chunked`. Its cells are edited at run time and the edits saved (TILE-17, review), on its layers that do not stream too (TILE-20, review).
7. The agent surface and a world-editor paint tool. Agent surface built (TILE-04); the paint tool is the studio's.
8. Collision grids and kinematic queries: `CellClasses`, `CellGrid`, `CollisionWorld` with chunks and blockers, `move_circle`, `raycast`, `line_of_sight`, `class_at` and `path_cost`. Built (TILE-06, done).

## Public API sketch

```rust
pub type TileId = u16;

pub struct TileSet {
    pub name: String,
    pub image: String,
    pub tile_width: u32,
    pub tile_height: u32,
    pub columns: u32,
    pub count: u32,
    pub flags: Vec<u32>,
    pub animations: Vec<TileAnimation>,
}
impl TileSet {
    pub fn validate(&self) -> Result<(), TilemapError>;
    pub fn has(&self, tile: TileId, flag: u32) -> bool;
    pub fn source_rect(&self, tile: TileId) -> Option<[u32; 4]>;
    pub fn frame(&self, tile: TileId, tick: u64) -> TileId;
}

pub struct Metatiles { pub width: u32, pub height: u32, pub tiles: Vec<TileId> }
pub struct TileLayer { pub width: u32, pub height: u32, pub tiles: Vec<TileId> }
impl TileLayer {
    pub fn from_metatiles(blocks: &[u16], wide: u32, high: u32, m: &Metatiles) -> Result<Self, TilemapError>;
    pub fn get(&self, col: i32, row: i32) -> Option<TileId>;
    pub fn visible(&self, set: &TileSet, view: PixelRect, origin: (i32, i32), tick: u64) -> Vec<TileDraw>;
}

// Object layers (TILE-02). Map pixels; anchors and rotation as in Tiled.
pub type ObjectId = u32;
#[non_exhaustive]
pub enum ObjectShape { Point, Rect { width: f32, height: f32 }, Polygon { points: Vec<(f32, f32)> } }
pub enum PropertyValue { Bool(bool), Int(i64), Float(f64), Text(String), Object(ObjectId) }
pub struct MapObject {
    pub id: ObjectId, pub name: String, pub kind: String, pub x: f32, pub y: f32,
    pub rotation: f32, pub shape: ObjectShape, pub solid: bool, pub blocks_rays: bool,
    pub properties: BTreeMap<String, PropertyValue>,
}
pub struct ObjectLayer { pub name: String, pub order: i16, pub objects: Vec<MapObject> }
impl TileMap {
    pub fn object(&self, id: ObjectId) -> Option<&MapObject>;
    pub fn objects_of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a MapObject> + 'a;
    pub fn validate(&self) -> Result<(), TilemapError>;
    pub fn add_solids(&self, world: &mut CollisionWorld, place: ObjectPlacement)
        -> Result<ObjectBlockers, TilemapError>;
}
pub struct ConvexBlocker { /* up to MAX_CONVEX_POINTS (8) points */ pub blocks_rays: bool }

// Imported maps (TILE-03).
pub const EMPTY_TILE: TileId = TileId::MAX;
pub const FLIP_X: u8 = 1; pub const FLIP_Y: u8 = 2; pub const FLIP_DIAGONAL: u8 = 4;
pub struct TileMapAsset { pub version: u16, pub tile_width: u32, pub tile_height: u32,
    pub width: u32, pub height: u32, pub tilesets: Vec<TileSet>, pub map: TileMap,
    pub values: Vec<ValueLayer>, pub properties: BTreeMap<String, PropertyValue> }
impl TileMap {
    pub fn visible_sets(&self, sets: &[TileSet], view: PixelRect, origin: (i32, i32), tick: u64,
                        pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
}

// euc_tilemap_cook
pub fn import_tiled(path: &str, bytes: &[u8], files: &BTreeMap<String, Vec<u8>>,
                    options: &ImportOptions) -> Result<Imported, ImportError>;
pub fn import_ldtk(path: &str, bytes: &[u8], level: &str, files: &BTreeMap<String, Vec<u8>>,
                   options: &ImportOptions) -> Result<Imported, ImportError>;
impl MapCooker<'_> {
    pub fn cook(&self, path: &str, level: Option<&str>, options: &ImportOptions,
                read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<CookedMap, ImportError>;
}
impl CollisionWorld { pub fn add_convex(&mut self, blocker: ConvexBlocker) -> BlockerId; }

// Chunked streamed layers (TILE-05). `.tilechunks`, MTCH version 1.
pub struct ChunkOptions { pub chunk_cells: u16, pub min_layer_cells: u32 }   // 32, 65_536
pub fn write_chunked(asset: &TileMapAsset, options: &ChunkOptions) -> Result<Vec<u8>, TilemapError>;
pub fn write_chunked_from(meta: &TileMapAsset, streamed: &[(LayerRef, bool)], chunk_cells: u16,
                          fill: &mut dyn FnMut(ChunkFill<'_>) -> Result<(), TilemapError>)
    -> Result<Vec<u8>, TilemapError>;                                          // TILE-18
pub enum LayerRef { Tile(u16), Value(u16) }
pub struct ChunkKey { pub layer: LayerRef, pub chunk: (u32, u32) }  // Ord: layer, row, column
impl ChunkedMap {
    pub const HEADER_BYTES: usize = 32;
    pub fn prefix_len(header: &[u8]) -> Result<u64, TilemapError>;
    pub fn decode(prefix: &[u8]) -> Result<Self, TilemapError>;
    pub fn open(io: &Io, path: &str) -> Result<Self, TilemapError>;      // load time only
    pub fn asset(&self) -> &TileMapAsset;
    pub fn chunk_cells(&self) -> u32;
    pub fn streamed(&self) -> impl Iterator<Item = StreamedLayer> + '_;
    pub fn chunk_range(&self, key: ChunkKey) -> Option<(u64, u32)>;
    pub fn load_whole(bytes: &[u8]) -> Result<TileMapAsset, TilemapError>;
}
pub trait ChunkSource {
    fn request(&mut self, id: u32, offset: u64, len: u32, urgent: bool);
    fn cancel(&mut self, id: u32);
    fn poll(&mut self, done: &mut Vec<(u32, Result<Vec<u8>, String>)>);
}
impl IoChunkReads { pub fn new(path: impl Into<String>) -> Self;
    pub fn with<'a>(&'a mut self, io: &'a Io) -> IoChunks<'a>; }   // IoChunks: ChunkSource
impl ChunkedMapOpen { pub fn start(io: &Io, path: &str) -> Self;
    pub fn poll(&mut self, io: &Io) -> Option<Result<ChunkedMap, TilemapError>>; }
pub struct StreamMargins { pub load_px: u32, pub unload_px: u32 }
pub enum CellRead<T> { Cell(T), NotResident, Outside }
impl StreamedTileMap {
    pub fn new(map: ChunkedMap, margins: StreamMargins) -> Result<Self, TilemapError>;
    pub fn update(&mut self, views: &[PixelRect], origin: (i32, i32),
                  source: &mut dyn ChunkSource) -> &TileStreamChanges;
    pub fn visible_sets(&self, sets: &[TileSet], view: PixelRect, origin: (i32, i32), tick: u64,
                        pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
    pub fn tile(&self, layer: u16, col: i32, row: i32) -> CellRead<TileId>;
    pub fn value(&self, layer: u16, col: i32, row: i32) -> CellRead<u8>;
    pub fn ready(&self, area: PixelRect, origin: (i32, i32)) -> bool;
    pub fn value_cells(&self, layer: u16, key: (i32, i32), chunk: (u32, u32), outside: u8)
        -> Option<CellGrid>;
    pub fn tile_cells(&self, layer: u16, set: &TileSet, key: (i32, i32), chunk: (u32, u32),
                      outside: u8, value: impl Fn(u32) -> u8) -> Option<CellGrid>;
    pub fn stats(&self) -> TileStreamStats;
    pub fn charge_to(&mut self, residency: &Arc<ResidencyManager>, id: AssetId);  // TILE-19
    // Run-time edits (TILE-17), on every layer (TILE-20).
    pub fn set_tile(&mut self, layer: u16, col: i32, row: i32, tile: TileId, flip: u8)
        -> Result<(), TilemapError>;
    pub fn set_value(&mut self, layer: u16, col: i32, row: i32, value: u8)
        -> Result<(), TilemapError>;
    pub fn reset_cell(&mut self, layer: LayerRef, col: i32, row: i32)
        -> Result<bool, TilemapError>;                               // TILE-20
    pub fn save_edits(&self) -> TileEdits;
    pub fn restore_edits(&mut self, edits: &TileEdits) -> Result<(), TilemapError>;
}
pub struct TileEdits { pub layers: Vec<LayerEdits> }                 // serde
pub struct LayerEdits { pub layer: LayerRef, pub width: u32, pub height: u32,
                        pub cells: Vec<(u32, u32, u16, u8)> }        // column, row, tile or value, flip
impl CollisionWorld { pub fn set_cell(&mut self, cell: (i32, i32), value: u8) -> bool; }
// euc_tilemap_cook
impl MapCooker<'_> {
    pub fn cook_chunked(&self, path: &str, level: Option<&str>, options: &ImportOptions,
                        chunks: &ChunkOptions, read: &dyn Fn(&str) -> Result<Vec<u8>, String>)
        -> Result<CookedMap, ImportError>;   // step euc.tilemap.chunks
    pub fn cook_world(&self, path: &str, world: Option<&str>, options: &ImportOptions,
                      chunks: &ChunkOptions, read: &dyn Fn(&str) -> Result<Vec<u8>, String>)
        -> Result<CookedMap, ImportError>;   // step euc.tilemap.world (TILE-18)
}
pub fn convex_pieces(points: &[Vec2]) -> Result<Vec<Vec<Vec2>>, TilemapError>;
```

## Agent surface

Registered under `tilemap.` by `euc_tilemap`'s `tools` feature (TILE-04). A map is a `.tilemap.ron` file, or for every command but `tilemap.paint` a chunked `.tilechunks` file (TILE-16), under the project root, named by its path. Reads need `asset.read`; `tilemap.paint` writes the map file and needs `asset.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `tilemap.list` | — | `{dir, total, truncated, maps: [{map, width, height, tile_size, layers, value_layers, object_layers, streamed_layers?} or {map, error}]}` | None |
| `tilemap.info` | `{map}` | `{map, version, width, height, tile_size, tilesets, layers, value_layers, object_layers, properties, chunk_cells?}`; a streamed layer has `streamed: {chunks, stored_chunks, bytes}` | None |
| `tilemap.read` | `{map, layer, col?, row?, width?, height?}` | `{map, layer, kind, col, row, width, height, rows, flips?}` (at most 4,096 cells) | None |
| `tilemap.paint` | `{map, layer, cells?: [{col, row, tile, flip?}], fill?: {col, row, width, height, tile, flip?}, dry_run?}` | `{map, layer, kind, painted, changed, written, previous, previous_truncated}` | Writes the map file when it validates |
| `tilemap.validate` | `{map}` | `{map, ok, error?}` | None |

## Performance budgets

Measured on the reference machine (README §2.1), optimised. Benches in `euc_tilemap/tests`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `path_cost` on all 16,384 cells of a 128 × 128 map with 500 blockers | ≤ 2 ms | 10 ms | `bench_path_cost_500_blockers` |
| One frame of a streamed map: `update` with no changes and both `visible_sets` passes, 1920 × 1080 view of 16 px tiles over 4 resident streamed layers of 1024 × 1024 cells in 32-cell chunks | ≤ 1 ms | 4 ms | `bench_streamed_draw_1080p` |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1 | Tilesets, flags, animations, metatiles, layers, patterns, visibility | A 2D game needs several layers, an editor, or maps larger than memory |
| v2 | When a 2D game needs it | Multi-layer maps, object layers, Tiled/LDtk import, chunked streamed layers, editor painting, agent surface | — |

## Risks and open questions

- **Open question: collision over cell grids** (TILE-06). The spec says the module knows nothing of movement or collision response, while 2D games need grid collision queries and a circle that slides.
  - **Resolution (delegated review, 2026-10-30):** the module owns cell grids and kinematic queries against them: cell classes the game defines, chunked grids from an image channel or a tile layer, oriented-box blockers, `class_at`, `path_cost`, `raycast`, `line_of_sight` and `move_circle`. What a pawn does on contact (speeds, facing, response policy) stays in the gameplay framework, and rigid-body 2D physics is not in scope. Purpose, Out of scope and What to build change to match, and Depends on becomes `euc_math`. See `reviews/2d-engine-recommendations-decision.md`. Ollie marks this Decided.
