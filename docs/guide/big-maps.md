# Stream a large 2D map

A map that does not fit in memory, or that would take too long to load whole, is cooked in
chunks and streamed around the camera. The engine reads the chunks near the views by byte range,
from the content folder, the cooked package or HTTP alike, draws what it holds, and feeds the
collision regions from the same chunks. (Built in TILE-05.)

## Cook it in chunks

Cook the map with `euc_tilemap_cook::MapCooker::cook_chunked` instead of `cook`, and write the
bytes beside your other content as `<name>.tilechunks`. The cook packs the file as it is.

```rust
let chunks = ChunkOptions { chunk_cells: 32, min_layer_cells: 65_536 }; // the defaults
let cooked = cooker.cook_chunked("maps/world.tmx", None, &import_options, &chunks, &read)?;
std::fs::write(content_dir.join("maps/world.tilechunks"), &cooked.bytes)?;
```

- **What streams:** tile layers with no parallax and value layers whose cells are the map's
  tiles, each of at least `min_layer_cells` cells. Small layers, parallax layers, tile sets,
  object layers and properties stay in the map's meta, always resident.
- **The chunk size** (16 to 256 cells, a power of two) is fixed per map. On a layer thousands of
  cells wide, 64-cell chunks cost fewer reads than 32 once a row of chunks holds more bytes than
  `io.coalesce_gap_kb`. Chunks whose cells are
  all empty take no bytes and no read.
- `euc_tilemap::write_chunked` does the same from a `TileMapAsset` you built yourself, and
  `ChunkedMap::load_whole` reads a chunked file back whole (for tools and small maps).

## Open and stream it

```rust
let map = ChunkedMap::open(content.io(), "maps/world.tilechunks")?;   // load time: it waits
let mut world_map = StreamedTileMap::new(map, StreamMargins { load_px: 256, unload_px: 768 })?;
let mut reads = IoChunkReads::new("maps/world.tilechunks");

// Each frame: the views you draw or simulate, with the ground layer's corner at `origin`.
world_map.update(&[camera_rect, hold_area], origin, &mut reads.with(content.io()));
let below = world_map.visible_sets(&sets, camera_rect, origin, tick, DrawPass::Below, Some(ABOVE));
let above = world_map.visible_sets(&sets, camera_rect, origin, tick, DrawPass::Above, Some(ABOVE));
```

`ChunkedMapOpen::start` and `poll` open a map without waiting, for a loading screen that keeps
drawing. Resident chunks draw exactly as `TileMap::visible_sets` draws the whole map; a chunk not
read yet draws nothing for that frame. Set the margins from your camera's speed: the load margin
is how far ahead to read, the unload margin how far a chunk may stay. `tile.stream_budget_mb` and
`tile.stream_max_requests` are the settings (`apply_setting`); `stats()` says what is resident,
in flight, failed or missing from a view, and `over_budget` when the views alone need more than
the budget. `update`'s changes list each failed read once; it is asked for again after it leaves
the load areas.

To see the map's memory in the IO overlay and `io_residency`, charge it once after making it, with
an id no other map uses:

```rust
let id = euc_asset_db::AssetId::from_path("maps/world.tilechunks");
world_map.charge_to(content.io().residency(), id);
```

It shows as one pinned `world` asset holding the resident chunks' bytes, until the map drops. The
map alone still decides which chunks to drop. The bytes count against the world category's budget
(its 5% share of `io.streaming_pool_mb`), so other streamed world assets may be evicted to make
room.

## Collision from the same chunks: hold the tick

Feed `StreamedRegions` from the streamed value layer inside its `load` callback. World cell
`(c, r)` is layer cell `(c, r)`.

```rust
// Before each fixed tick: the regions it can load, snapped out to whole regions, in pixels.
let reach = load_radius + max_move_per_tick;
let hold_area = region_squares_within(player.pos, reach);      // your conversion to pixels
world_map.update(&[camera_rect, hold_area], origin, &mut reads.with(content.io()));
if !world_map.ready(hold_area, origin) {
    return; // hold the tick: a hitch, never a different simulation
}
regions.update(&mut collision, player.pos, |load| {
    if let Some(cells) = world_map.value_cells(WALLS, load.key(), load.world().chunk_cells(), OUTSIDE) {
        let _ = load.set_cells(cells);
    }
}, |_| {});
```

- **Hold the fixed tick until `ready` is true** for every region the tick can load: the load
  radius plus the tick's largest move, snapped out to whole regions. Pass that area to `update`
  as one of the views so it is read. Then every `load` finds its chunks, and a replay or another
  machine runs the same ticks bit for bit whenever the bytes arrived.
- **A `load` that gets `None` is a bug in your hold.** The region then reads as the world's
  `outside` value, which fails closed, but replays diverge.
- `tile_cells` does the same from a tile layer through your flag function, as
  `CellGrid::from_layer` does.
- `tile(layer, col, row)` and `value(layer, col, row)` read one cell: `Cell`, `NotResident` or
  `Outside`. Drawing may use them freely; the simulation only under the hold.

## Change cells while the game runs

`set_tile` and `set_value` edit a streamed layer's cell: a wall broken, a crop planted, a door
opened. The edit draws and reads at once if its chunk is resident, and is kept when the chunk is
dropped and read again. (Built in TILE-17.)

```rust
world_map.set_value(WALLS, col, row, FLOOR)?;
world_map.set_tile(GROUND, col, row, RUBBLE, 0)?;   // the last argument is the flip
collision.set_cell((col, row), FLOOR);              // a region already laid out
```

- **Write the collision cell too.** A region laid out after the edit gets it from `value_cells` or
  `tile_cells`; one laid out before keeps its cells, so `CollisionWorld::set_cell` writes the same
  cell there. It returns false when the region is not laid out, which is fine.
- **The chunk need not be resident.** The edit is kept either way, and shows once the chunk is in;
  until then the cell reads `NotResident`. An edit's result never depends on load timing, so edits
  made on the fixed tick replay the same.
- **Only streamed layers take edits.** A layer under `min_layer_cells` stays in the meta and
  refuses them; lower `min_layer_cells` when cooking if the game edits it. A parallax layer never
  streams whatever `min_layer_cells` is, so it takes no edits (TILE-20).
- **`tile.stream_edits_mb`** (default 16, about a million cells) bounds the edits. Past it, a cell
  not edited before is refused with an error and nothing changes; edited cells can still change.
  `stats()` gives `edited_cells`, `edit_bytes` and `edit_limit_bytes`. The bytes are outside
  `tile.stream_budget_mb` and are part of what `charge_to` counts, from the next `update`.

**Save them** with the game's own save. `save_edits` gives a `TileEdits`, which is `serde` data
holding only the edited cells:

```rust
save.map_edits = world_map.save_edits();

// Loading: every edit is replaced by the save's, or none if it does not fit the map.
world_map.restore_edits(&save.map_edits)?;
regions.unload_all(&mut collision, |_| {});   // laid out again by the next update
```

A map cooked again with another chunk size still takes the save. One whose layer changed size, or
no longer streams, refuses it.

## Look at it with the agent tools

`tilemap_list`, `tilemap_info`, `tilemap_read` and `tilemap_validate` take `.tilechunks` maps, and
read only the parts they need, so they work on a map larger than memory. `tilemap_paint` does not:
the file is cook output, so change the map's source and cook it again.

## Not built yet

- Editing the layers that do not stream (small and parallax layers) through `StreamedTileMap`, and
  setting one cell back to the cooked map's.
- Tiled `.world` files, LDtk multi-level worlds and layers past the import's 16 M cells
  (TILE-18).

## Updating a map players already have saves on

- **Add foliage types at the end of the table.** A save names a felled tree by its type's place in the
  world's `FoliageType` list. Inserting, removing or reordering a type brings felled trees back.
- **Cook the shader pipelines again when the engine's ground-cover stages change.** The game's cooked
  pipeline payload lists them, and TERR-10 (grass that bends underfoot) changed them.
