# Stream a large 2D map

A map that does not fit in memory, or that would take too long to load whole, is cooked in
chunks and streamed around the camera. The engine reads the chunks near the views by byte range,
from the content folder, the cooked package or HTTP alike, draws what it holds, and feeds the
collision regions from the same chunks. (Built in TILE-05.)

## Cook it in chunks

Cook the map with `eucalyptus-cook tilemap chunks`. It writes `<name>.tilechunks` beside the map,
and the release cook packs that file as it is. Run it from the engine folder, giving `--project`
your game's folder. Build both programs first: `eucalyptus-cook` finds `eucalyptus-cook-tilemap`
beside itself. (Built in TILE-18.)

```bash
cargo build -p euc_asset_pipeline -p euc_tilemap_cook --bins
target/debug/eucalyptus-cook tilemap chunks --project <game> --map maps/world.tmx \
    --options <game>/maps/import.ron
```

`--map` is a path under the project's `content` folder. `--options` is a RON file of the import's
marks, such as `(tile_flags: {"wall": 1}, solid: ["rock"])`; a key it does not know is refused.
`--level` picks an LDtk level, and `tilemap import` makes a `.tilemap.ron` map that does not
stream. In your own tool, call `euc_tilemap_cook::MapCooker::cook_chunked` instead:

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

## Join many maps into one world

Draw a large world as many maps, and cook them into one `.tilechunks` file: a Tiled `.world` file
as `--map maps/overworld.world`, or an LDtk project with no `--level` (`--world` names one of
several). `MapCooker::cook_world` does the same from code. The result opens and streams as any
other chunked map. (Built in TILE-18.)

- **Layers join by name.** Maps share a layer when its name, tile set, draw order, offset within a
  tile, hidden flag and properties match, so keep those the same in every map. A layer that
  differs becomes a layer of its own beside the first, which costs memory and drawing.
- **All maps need the same tile size.** Place them on the tile grid: one that is off it gets its
  own layers, and the cook warns.
- **Two maps may not fill the same cell of the same layer.** The cook refuses it and names
  the cell and the second map.
- **The joined map starts at the world's top-left corner.** The object layer `world_maps`
  (`WORLD_MAPS_LAYER`) lists each map as a rectangle with its name and properties. That layer's
  own `x` and `y` properties are the world pixel of the joined map's corner; subtract them from a
  world position to get a map position.
- **Object ids are new,** unique across the world, and references between objects follow them.
  Find objects by name or kind, not by the editor's id.
- **Parallax layers stay each map's own** and always resident. LDtk levels at another world depth
  keep their own layers, with a `world_depth` property.
- **Limits:** a streamed layer holds up to 1 G cells (32,768 on each side) and a map's streamed
  layers 4 G together. A map has at most 4 M chunks, empty ones included, so use 64-cell chunks for
  the largest worlds. Each source map stays within the import's 16 M cells a layer, and the maps of
  a world within 512 M cells together.
- A `.world` file that finds its maps by file-name patterns is refused. List the maps in it.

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
is how far ahead to read, the unload margin how far a chunk may stay. A 256 px load margin keeps
up with a camera at 12 px a frame on a hard disk, and at 96 px on an SSD. For a faster camera on a
hard disk, use a larger margin and 64-cell chunks. `tile.stream_budget_mb` and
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
map alone still decides which chunks to drop. The bytes count against the world category's budget,
so other streamed world assets may be evicted to make room. That budget is `io.budget_world_mb`,
or 5% of `io.streaming_pool_mb` while it is 0: 512 MB of the default pool, but only 25 MB of a
512 MB one. On a small pool, set it above `tile.stream_budget_mb` plus `tile.stream_edits_mb` (for
each map) plus what your other streamed world assets need. (Built in IO-39.)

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

`set_tile` and `set_value` edit a cell of any tile or value layer: a wall broken, a crop planted, a
door opened. The edit draws and reads at once if its chunk is resident, and is kept when the chunk is
dropped and read again. (Built in TILE-17 and TILE-20.)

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
- **Layers that do not stream take edits too**, small and parallax ones, by the same calls. Their
  cells are always there, so the edit shows at once. Read them with `tile` and `value`:
  `world_map.map()` still gives the cooked cells.
- **Set one cell back** to the cooked map's with `reset_cell(LayerRef::Value(WALLS), col, row)`. It
  returns whether the cell was edited, and frees what the edit counted for. To put the
  cooked cell back in the collision world, read it with `value` when its chunk is resident, or lay
  the region out again.
- **`tile.stream_edits_mb`** (default 16, about a million cells) bounds the edits of all the map's
  layers together. Past it, a cell not edited before is refused with an error and nothing changes;
  edited cells can still change.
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

A map cooked again with another chunk size or another `min_layer_cells` still takes the save. One whose
layer changed size, or is gone, refuses it.

## Look at it with the agent tools

`tilemap_list`, `tilemap_info`, `tilemap_read` and `tilemap_validate` take `.tilechunks` maps, and
read only the parts they need, so they work on a map larger than memory. `tilemap_paint` does not:
the file is cook output, so change the map's source and cook it again.

## Not built yet

- Tiled `.world` files that name their maps by pattern.

## Updating a map players already have saves on

- **Never change a foliage type's `id`.** Saves name a felled tree by it, and where the trees stand
  depends on it. Give a new type the next number and write it anywhere in the list
  (`foliage_table` sorts it); a gap, a repeat or a missing `id` is refused. A type you take out of the
  world keeps its entry, with no rule and no placement. Never give its number to another type: the
  engine cannot see that a number was used before, and the old type's felled trees would then be
  looked for among the new one's.
- **Cook the shader pipelines again when the engine's ground-cover stages change.** The game's cooked
  pipeline payload lists them, and TERR-10 (grass that bends underfoot) changed them.
