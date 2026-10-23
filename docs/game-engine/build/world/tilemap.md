# Tilemap build spec (`euc_tilemap`)

| | |
|---|---|
| Module spec | [world/tilemap.md](../../modules/world/tilemap.md) |
| Crates | `euc_tilemap` (L3) |
| Level now | v1 |
| Next level | layered maps for 2D games (M1), v2 when a 2D game needs it |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (806 lines, 9 tests): `TileSet` (flags, animations, versioned RON, `validate`),
  `Metatiles`, `TileLayer` (`from_metatiles`, `get`, `set`, `visible`), `TilePattern`, `TileDraw`,
  `PixelRect`. A 2D game drew every map, its neighbours and borders with it. `TileMap` and
  `MapLayer` stack layers in a stable draw order with parallax, and `visible` splits them into
  `DrawPass::Below` and `Above` by order and the game's above flag; `tile.animate` is read
  (TILE-01, review).
- **Missing:** object layers, Tiled and LDtk import, autotiling,
  collision shapes, chunked layers, the agent surface, the editor paint tool.

v2 has no phase: it starts when a 2D game needs it. Its WPs sit under P4 as a placeholder and can
move earlier.

## Work packages

### TILE-01 Layered maps with draw priority

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** A map holds several tile layers with a draw order, and a tile set can mark tiles that draw
over sprites, so a game draws "tiles below sprites, sprites, tiles above sprites" without redrawing
tiles by hand.

**Read first.** `src/lib.rs`.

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
3. Tests use generated tile sets; no game's tiles enter the engine.

**Tests.** `layers_draw_in_order`, `above_flag_tiles_go_to_above_pass`, `parallax_scales_origin`,
`animate_off_draws_first_frame`.

**Settings.** `tile.animate` gets `live: true`.

**Done when.** `cargo test -p euc_tilemap`; `cargo run -p xtask --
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
3. No game's content enters the engine; tests generate their tile sets.
