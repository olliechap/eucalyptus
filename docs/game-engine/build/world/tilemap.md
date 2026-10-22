# Tilemap build spec (`euc_tilemap`)

| | |
|---|---|
| Module spec | [world/tilemap.md](../../modules/world/tilemap.md) |
| Crates | `euc_tilemap` (L3) |
| Level now | v1 |
| Next level | layered maps for *Pokered* (M1), v2 when a 2D game needs it |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (560 lines, 5 tests): `TileSet` (flags, animations, versioned RON, `validate`),
  `Metatiles`, `TileLayer` (`from_metatiles`, `get`, `set`, `visible`), `TilePattern`, `TileDraw`,
  `PixelRect`. *Pokered* draws every map, its neighbours and borders with it.
- **Missing:** several layers per map with draw order (an Open row in *Pokered*'s
  `docs/engine-improvements.md`), parallax, object layers, Tiled and LDtk import, autotiling,
  collision shapes, chunked layers, the agent surface, the editor paint tool. `tile.animate` is not
  read.

v2 has no phase: it starts when a 2D game needs it. Its WPs sit under P4 as a placeholder and can
move earlier.

## Work packages

### TILE-01 Layered maps with draw priority

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | todo |

**Goal.** A map holds several tile layers with a draw order, and a tile set can mark tiles that draw
over sprites, so a game draws "tiles below sprites, sprites, tiles above sprites" without redrawing
tiles by hand.

**Read first.** `src/lib.rs`; the tilemap row in `engine/games/pokered/docs/engine-improvements.md`;
how `engine/games/pokered/src/overworld.rs` draws maps and sprites today.

**API.**

```rust
pub struct MapLayer { pub name: String, pub tiles: TileLayer, pub order: i16, pub parallax: (f32, f32) }
pub struct TileMap { pub layers: Vec<MapLayer> } // kept sorted by `order`, stable
pub enum DrawPass { Below, Above }
impl TileMap {
    pub fn push(&mut self, layer: MapLayer);
    /// Draws for one pass: layers with order < 0 and tiles without `above_flag` go Below;
    /// layers with order > 0, and tiles with `above_flag` on any layer, go Above.
    pub fn visible(&self, set: &TileSet, view: PixelRect, origin: (i32, i32), tick: u64,
                   pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
}
```

Layer 0 is the ground. Parallax scales `origin` per layer (1.0 is no parallax). The flag is the
game's: the engine never names "grass".

**Steps.**
1. Add the types and tests in `euc_tilemap`.
2. Read `tile.animate` (off: `frame` returns the first frame) and mark it live.
3. Switch *Pokered*'s overworld to `TileMap` with its grass flag as `above_flag`, delete its hand
   redraw, and set the tilemap row in its `docs/engine-improvements.md` to Done. Do not read or add
   pack files; the tests use generated tile sets.

**Tests.** `layers_draw_in_order`, `above_flag_tiles_go_to_above_pass`, `parallax_scales_origin`,
`animate_off_draws_first_frame`, and a *Pokered* headless test that the grass flag tiles come back in
the Above pass.

**Settings.** `tile.animate` gets `live: true`.

**Done when.** `cargo test -p euc_tilemap`; `cargo test -p pokered`; `cargo run -p xtask --
check-settings`; `cargo run -p xtask -- ci`.

**Review.** No game names in the engine crate; draw order is stable for equal `order`.

### TILE-02 Object layers and per-tile collision

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-01 | todo |

**Scope.** Object layers (points, rectangles, polygons with properties) and collision shapes per tile
beyond flags, for 2D physics or grid movement.

**Spec.** What to build item 4.

### TILE-03 Tiled and LDtk import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02, APIPE-02 | todo |

**Scope.** `.tmx`, `.tmj` and LDtk import into `TileSet`, `TileMap` and object layers as an
asset-pipeline importer, with autotile rules where the format carries them.

**Spec.** What to build item 5.

### TILE-04 Agent surface and paint tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02 | todo |

**Scope.** `tilemap_*` tools to read and paint layers with contract tests, and a tile paint tool in the
world editor.

**Spec.** What to build item 7.

### TILE-05 Chunked streamed layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TILE-02, IO-02 | todo |

**Scope.** Layers split into chunks that stream through `euc_io`, for maps larger than memory.

**Spec.** What to build item 6; Evolution path v2.

## Module rules for implementers

1. The engine never names a game's tile meanings; flags are the game's.
2. Draw output is sorted and stable, so goldens do not churn.
3. *Pokered* content stays in the player's pack; tests generate their tile sets.
