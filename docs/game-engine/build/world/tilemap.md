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
  (TILE-01, done).
- `src/collision.rs` (TILE-06, done): `CellClasses`, `CellGrid` (from an image channel or a tile
  layer), and `CollisionWorld` with chunks, oriented-box blockers, `move_circle`, `raycast`,
  `line_of_sight`, `class_at` and `path_cost`; a bucket index of blockers and `move_blocker`
  (TILE-07, done). The crate depends on `euc_math`.
- `src/objects.rs`, `src/polygon.rs`, `src/convex.rs` (TILE-02, review): object layers of
  points, rectangles and polygons on `TileMap::objects`; convex polygon blockers in
  `CollisionWorld`; `convex_pieces` splits simple polygons; `TileMap::add_solids` feeds solid
  objects to a collision world.
- `euc_tilemap_cook` (TILE-03, done): Tiled (`.tmx`, `.tmj`, `.tsx`, `.tsj`) and LDtk
  (`.ldtk`, `.ldtkl`) import into `TileMapAsset` (`src/asset.rs` in `euc_tilemap`), and
  `MapCooker`, the cook step `euc.tilemap.import`. `euc_tilemap` gained empty cells, flips,
  margin and spacing, several sets per map (`visible_sets`), layer offsets, hidden layers,
  layer properties, value layers and ellipse, polyline and tile objects.
- `src/chunked.rs`, `src/chunk_io.rs`, `src/tile_stream.rs` (TILE-05, done): chunked maps
  (`.tilechunks`), read by range through `euc_io` and streamed around views by
  `StreamedTileMap`; `MapCooker::cook_chunked` in `euc_tilemap_cook`. The crate depends on
  `euc_io` too. `src/tile_edits.rs` (TILE-17, review) keeps the game's edits, to
  layers that do not stream too (TILE-20, review).
- `euc_tilemap_cook`'s `src/world.rs` and `eucalyptus-cook tilemap` (TILE-18, review): Tiled
  `.world` files and LDtk worlds joined into one chunked map, and the cook commands for every map.
- **Missing:** autotile rules, Tiled templates, per-tile collision shapes, the editor paint tool.

v2 has no phase: it starts when a 2D game needs it. Its WPs sit under P4 as a placeholder and can
move earlier.

## Work packages

### TILE-01 Layered maps with draw priority

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A10; record `reviews/done-sweep/TILE-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TILE-02 Object layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-01, TILE-06 | done |

**Goal.** A 2D map carries more than tiles: spawn points, trigger areas, doors, patrol corners
and the slopes and odd shapes of its walls. A `TileMap` holds named object layers of points,
rectangles and polygons, each object with an id, a name, the game's kind and properties; a
game finds objects by id, name or kind and asks which areas hold a point; and the objects
marked solid become exact blockers in a `CollisionWorld`, removable one object at a time (a
door opens). This is the shape TILE-03's Tiled and LDtk importers fill and TILE-04's tools
read and paint.

**Read first.** The tilemap module spec (Purpose and scope, What to build item 4, module
rules); `euc_tilemap/src/lib.rs` (`TileMap`, `MapLayer`, pixel space and `origin`) and
`src/collision.rs` (`Blocker`, `Shape`, the TILE-07 index, `deepest`, `raycast`,
`path_cost`, and the seeded comparison against the slot-order scan); TILE-06 and TILE-07
above. Consumers: `euc_gameplay_topdown` builds `CollisionWorld`s and adds blockers; the
renderer's pixel canvas draws `TileDraw`s a game hands it and draws nothing of a map itself,
so objects need no renderer change (a game draws its objects' sprites).

**Change.** `euc_tilemap` only: new `src/objects.rs` (the object types, queries and feeding
blockers), new `src/polygon.rs` (validation and convex decomposition), new
`src/objects_tests.rs`; `src/collision.rs` gains convex blockers beside boxes; `src/lib.rs`
gains `TileMap::objects`, `TileMap::validate` and the exports. The module spec's Public API
sketch, What to build item 4 and Implementation status; `progress.md` row 14a and the
Tilemaps row of the milestone table. No new dependency, no layer edge, no renderer change.

**Coordinates.** Objects are in the map's pixel space, like tiles: x right, y down, relative
to the ground layer's top-left corner. Following Tiled, which TILE-03 imports: an object's
`(x, y)` is its anchor; a rectangle extends `width` right and `height` down from it; a
polygon's points are offsets from it; `rotation` is in radians from +x toward +y (clockwise
on screen) about the anchor. Blockers are in metres, so feeding them takes an
`ObjectPlacement { metres_per_pixel, offset }`; for a collision grid made from a tile layer
with `cell_size` metres per tile, `metres_per_pixel` is `cell_size / tile_width`.

**Why polygons are exact, not boxes or cells.** A polygon marked solid is a slope, a
diagonal wall or a rock outline. Rasterising it into cells or covering it with boxes changes
what it blocks and makes a circle catch on steps that are not there. So `CollisionWorld`
takes convex polygons of up to `MAX_CONVEX_POINTS` (8) points as blockers beside the boxes,
in the same slots, index and tie rules, and a concave polygon is split into convex pieces
when it is fed (ear clipping, then Hertel–Mehlhorn merging of pieces while they stay convex
and small enough). One object may therefore own several blocker ids.

**API.**

```rust
// collision.rs
pub const MAX_CONVEX_POINTS: usize = 8;
/// A solid convex polygon beside the cells, in metres; points in either winding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConvexBlocker { /* points, count, */ pub blocks_rays: bool }
impl ConvexBlocker {
    /// 3..=8 finite points, strictly convex once collinear points are dropped, non-zero area.
    pub fn new(points: &[Vec2], blocks_rays: bool) -> Result<Self, TilemapError>;
    pub fn points(&self) -> &[Vec2];
}
impl CollisionWorld {
    pub fn add_convex(&mut self, blocker: ConvexBlocker) -> BlockerId;
    /// Replaces a slot's shape with this polygon, keeping the id (as `move_blocker` does).
    pub fn move_convex(&mut self, id: BlockerId, blocker: ConvexBlocker) -> bool;
}

// polygon.rs
pub const MAX_POLYGON_POINTS: usize = 256;
/// A simple polygon's convex pieces, each of at most MAX_CONVEX_POINTS points.
pub fn convex_pieces(points: &[Vec2]) -> Result<Vec<Vec<Vec2>>, TilemapError>;

// objects.rs
pub type ObjectId = u32;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ObjectShape { Point, Rect { width: f32, height: f32 }, Polygon { points: Vec<(f32, f32)> } }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue { Bool(bool), Int(i64), Float(f64), Text(String), Object(ObjectId) }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapObject {
    pub id: ObjectId, pub name: String, pub kind: String,
    pub x: f32, pub y: f32, pub rotation: f32, pub shape: ObjectShape,
    pub solid: bool, pub blocks_rays: bool,            // serde defaults: false, true
    pub properties: BTreeMap<String, PropertyValue>,
}
impl MapObject {
    pub fn new(id: ObjectId, kind: impl Into<String>, x: f32, y: f32, shape: ObjectShape) -> Self;
    pub fn validate(&self) -> Result<(), TilemapError>;
    /// The outline in map pixels after rotation: one point, four corners or the polygon.
    pub fn outline(&self) -> Vec<(f32, f32)>;
    /// Axis-aligned bounds of the outline: min x, min y, max x, max y.
    pub fn bounds(&self) -> [f32; 4];
    /// Whether an area holds `point` (edges included); a point object holds nothing.
    pub fn contains(&self, point: (f32, f32)) -> bool;
    pub fn property(&self, key: &str) -> Option<&PropertyValue>;
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectLayer { pub name: String, pub order: i16, pub objects: Vec<MapObject> }
impl ObjectLayer {
    pub fn new(name: impl Into<String>, order: i16) -> Self;
    pub fn get(&self, id: ObjectId) -> Option<&MapObject>;
    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut MapObject>;
    /// Objects whose area holds `point`, in layer order.
    pub fn objects_at(&self, point: (f32, f32)) -> impl Iterator<Item = &MapObject>;
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectPlacement { pub metres_per_pixel: f32, pub offset: Vec2 }
/// The blockers fed objects own, by object id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectBlockers { /* BTreeMap<ObjectId, Vec<BlockerId>> */ }
impl ObjectBlockers {
    pub fn get(&self, id: ObjectId) -> &[BlockerId];
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, &[BlockerId])>;
    pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool;
    /// Removes one object's blockers from the world (a door opens); false when it owns none.
    pub fn remove_object(&mut self, world: &mut CollisionWorld, id: ObjectId) -> bool;
    pub fn remove_all(&mut self, world: &mut CollisionWorld);
}

// lib.rs
pub struct TileMap { pub layers: Vec<MapLayer>, pub objects: Vec<ObjectLayer>, pub animate: bool }
impl TileMap {
    pub fn push_objects(&mut self, layer: ObjectLayer);        // kept sorted by order, stable
    pub fn object_layer(&self, name: &str) -> Option<&ObjectLayer>;
    pub fn object(&self, id: ObjectId) -> Option<&MapObject>;
    pub fn object_named(&self, name: &str) -> Option<&MapObject>; // first in layer order
    pub fn objects_of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a MapObject> + 'a;
    pub fn next_object_id(&self) -> ObjectId;                  // one past the largest
    /// Object ids unique across the map, every object valid.
    pub fn validate(&self) -> Result<(), TilemapError>;
    /// Validates every solid object first, then adds its blockers in layer and object order:
    /// a rectangle as one oriented box, a polygon as its convex pieces.
    pub fn add_solids(&self, world: &mut CollisionWorld, place: ObjectPlacement)
        -> Result<ObjectBlockers, TilemapError>;
}
pub enum TilemapError { /* … */ Object(String) }
```

**Steps.**
1. `collision.rs`: the box `Shape` stays as it is; the slot holds a `Piece` that is a box or a
   convex polygon, with `push`, `ray`, `covers` (a point, for `path_cost`), `blocks_rays` and
   `bounds` on both. The convex polygon keeps its points, outward unit normals and plane
   offsets, made once on add (normals need one `sqrt` each). Circle push: outside, the nearest
   point over the edges; inside, out through the edge of least penetration, depth = radius +
   distance to it, as the box does. Ray: clipping against the edge planes (Cyrus–Beck); an
   origin inside is a hit at 0 with the normal against the ray, as the box gives. Index,
   ties, `near` and `along` are unchanged; a box's bounds are computed as before, so box-only
   worlds give the same bits. `move_blocker` and `move_convex` may change a slot's kind.
2. `polygon.rs`: drop exactly collinear and repeated points, check finiteness, at least 3
   points, at most `MAX_POLYGON_POINTS`, no two non-adjacent edges touching, non-zero area;
   orientation tests in `f64`. Ear clipping (the first ear
   in point order each round), then Hertel–Mehlhorn: walk the diagonals in the order they
   were made and remove one when the merged piece is still convex and has at most
   `MAX_CONVEX_POINTS` points. A convex input is returned whole, or fanned into pieces of up
   to 8 points when it has more.
3. `objects.rs`: the types, serde with defaults (`rotation` 0, `solid` false, `blocks_rays`
   true, empty `properties`); `validate` (finite numbers, rectangle sizes ≥ 0 and > 0 when
   solid, polygons through `convex_pieces`); `outline` with `euc_math::det::{sin, cos}`;
   `contains` by an even-odd crossing test over the outline, edges counted inside; lookups.
4. `TileMap`: `objects` with `#[serde(default)]`, so maps saved before read back; the lookups;
   `validate`; `add_solids`, which validates every solid object before adding any blocker,
   then makes a rectangle one `Blocker` (centre at the anchor plus the rotated half size,
   angle = rotation) and a polygon one `ConvexBlocker` per piece, all through the placement.
5. Tests generate every map; no game's names or content.

**Tests.** `collision.rs`: `convex_blocker_rejects_bad_polygons`,
`move_circle_slides_along_a_convex_slope`, `raycast_hits_a_convex_blocker_with_its_face_normal`,
`path_cost_skips_cells_under_convex_blockers`, `a_square_convex_blocker_matches_the_box`
(the same square as both kinds gives the same moves and hits to within 0.1 mm), and the seeded comparison with
the scan extended with convex blockers. `polygon.rs`: `convex_pieces_cover_the_polygon_exactly`
(area sums and sampled points against the even-odd test, for an L, a U, a star, a comb and a
seeded set of random simple polygons), `pieces_are_convex_and_small`,
`self_intersecting_and_degenerate_polygons_are_refused`, `decomposition_repeats_exactly`.
`objects_tests.rs`: `object_layers_round_trip_through_ron_with_defaults`,
`a_map_saved_without_objects_reads_back`, `ids_must_be_unique_across_the_map`,
`objects_are_found_by_id_name_and_kind`, `areas_hold_points_after_rotation`,
`solid_rectangles_and_polygons_become_blockers`, `non_solid_objects_add_nothing`,
`a_see_through_solid_stops_moves_not_rays`, `opening_a_door_removes_its_blockers`,
`a_bad_solid_object_adds_no_blockers`, `placement_scales_and_offsets`.

**Settings.** None. Which objects are solid is map data, not a setting.

**Done when.** `cargo test -p euc_tilemap -p euc_gameplay_topdown -p euc_iso`; `cargo clippy
-p euc_tilemap --all-targets -- -D warnings`; `cargo run -p xtask -- check-server`;
`cargo run -p xtask -- ci`.

**Review.** No game names (spawn, door, enemy) in the crate's API; kinds and properties are
strings the game defines. Feeding is all or nothing. Queries still do not allocate (convex
pieces are fixed arrays), use only + − × ÷ and `sqrt`, and a world with only boxes gives the
same bits as before. The comparison with the slot-order scan covers convex blockers.

**Built (review).** As above, all in `euc_tilemap` (`objects.rs`, `polygon.rs`, `convex.rs`,
`objects_tests.rs`, and the slot change in `collision.rs`); no other crate, no new dependency,
no layer edge, no setting, no renderer change.

Provisional on: the person review of this package; TILE-03 confirming that Tiled's and LDtk's
objects map onto these types without loss for the cases it imports.

Choices made here, and why:
- **Polygons are exact convex blockers, not boxes or cells.** `CollisionWorld`'s slots now hold
  a box or a convex polygon of up to 8 points (`ConvexBlocker`, `add_convex`, `move_convex`),
  under the same index, slot order and tie rules. A slope then slides a circle along its real
  face; boxes or cells would give steps. Queries still do not allocate (fixed arrays), use only
  + − × ÷ and `sqrt`, and a world of boxes only gives the same bits as before: the box's
  bounds, cover test, push and ray are the old code moved behind a `match`.
- **Concave polygons are split when fed** (`convex_pieces`: ear clipping, then
  Hertel–Mehlhorn merging, at most 256 points): an L is 2 pieces, a U 3. One object may own
  several blocker ids, so `add_solids` returns `ObjectBlockers` by object id, and
  `remove_object` takes all of an object's blockers away at once (a door opens).
- **Tiled's conventions for placement** (anchor at the top-left of a rectangle, polygon
  points as offsets, rotation about the anchor), in radians from +x toward +y like `Blocker`,
  because TILE-03 imports Tiled first and LDtk's pivots convert to it. Objects stay in map
  pixels; `ObjectPlacement` (metres per pixel and an offset) moves them into the collision
  world's metres.
- **`solid` and `blocks_rays` are fields, not a property the engine reads**, so the engine
  never names a property key; an importer maps the source's own marking onto them. A solid
  object that does not block rays is a window.
- **`ObjectShape` is `#[non_exhaustive]`** so TILE-03 can add ellipses, polylines and tile
  objects without breaking games that match on it.
- **Feeding is all or nothing:** `add_solids` validates the whole map (every object, ids unique
  across the map) and the placement, makes every blocker, and only then adds them.
- **Areas use the even-odd rule with edges inside**, in the object's own frame, so a rotated
  trigger area tests a point without rotating its outline.
- **The seeded comparison against the slot-order scan** now also holds 40 convex blockers per
  seed, squares that tie exactly with boxes, and slots that change kind both ways.

Still open:
- Ellipses, polylines, tile objects and text objects (Tiled) and entity references beyond
  `PropertyValue::Object`: TILE-03 adds what its importers need.
- Map- and layer-level properties are not stored yet; TILE-03 adds them with serde defaults if
  an importer needs them.
- Objects are static data: a game that moves a solid object calls `move_blocker` or
  `move_convex` on its ids itself.

Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P12:
- `CollisionWorld` gains convex polygon blockers beside boxes (`collision.rs`'s `Piece`), a
  change to a `done` package's code (TILE-06, TILE-07): every earlier collision test passes
  unchanged.
- The 8-point cap on a convex piece and the 256-point cap on a fed polygon.
- No game names in the API: kinds and property keys are the game's strings.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #677 (no B or S) and its clippy in `ci-logs/done-sweep/extra-b27.log`; person checks met (P12); record `reviews/done-sweep/TILE-02.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### TILE-03 Tiled and LDtk import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02, APIPE-02 | done |

**Goal.** A 2D game made in Tiled or LDtk loads its maps without a converter of its own. A
Tiled map (`.tmx` or `.tmj`, with its `.tsx` or `.tsj` tile sets) or one level of an LDtk
project (`.ldtk`, with its `.ldtkl` level files) cooks to one `TileMapAsset`: the tile sets
as `TileSet`s, the tile layers as `MapLayer`s with flips, offsets and parallax, LDtk's
IntGrid layers as value grids a `CellGrid` is made from, the object layers and entities as
`ObjectLayer`s, and the properties of the map, layers and objects. Which tiles carry which
flags, which objects are solid and which layers draw above sprites are the game's marks,
handed to the import as `ImportOptions`; the engine names none. Import is a cached,
deterministic cook step, and a malformed file is an error that says where, never a panic.

**Read first.** The tilemap module spec (What to build item 5, module rules); TILE-01's and
TILE-02's Built paragraphs above (layers, draw passes, object layers and Tiled's anchor
conventions); `euc_tilemap/src/lib.rs` and `src/objects.rs`; `euc_ddc`'s `CookStep`,
`CookCtx` and `StepRunner` (APIPE-09), and a module cook crate that uses them
(`euc_terrain_cook/src/cache.rs`); the asset pipeline's importers for their limits and
robustness tests (APIPE-02, APIPE-03). The formats: Tiled's TMX and JSON map formats (1.10)
and LDtk's JSON schema (1.5); no file of either is copied into the repository.

**Change.** New crate `euc_tilemap_cook` (L3, the tilemap module's cook side, like
`euc_terrain_cook`): `engine/layers.ron` gains its layer and the peer edge
`("euc_tilemap_cook", "euc_tilemap")`, `engine/Cargo.toml` its member and workspace entry,
and `miniz_oxide` 0.8 (MIT OR Zlib OR Apache-2.0, already in the lock through `png`) for
zlib and gzip tile data; zstd tile data goes through `euc_compress`. `euc_tilemap` gains the
data the formats carry that it could not hold: an empty cell, per-cell flips, a tile set's
margin and spacing, several tile sets per map, layer offsets, hidden layers, layer
properties, ellipse, polyline and tile objects, and the cooked `TileMapAsset`. The module
spec's Crate(s), Public API sketch, What to build item 5 and Implementation status;
`progress.md` row 14a and the Tilemaps row of the milestone table. The asset pipeline
crate is not changed: it sits at L1 and cannot see `euc_tilemap`'s types, so the import is
a module cook step through `euc_ddc`, as terrain's and world partition's are.

**Why the runtime types grow.** A converter that drops what it cannot hold is worse than
none: a Tiled map uses empty cells, flipped tiles, several tile sets and spaced sheets as a
matter of course. Each addition has a serde default, so maps and tile sets saved before
read back unchanged, and `TileMap::visible` with one set behaves as before for them.

**API.**

```rust
// euc_tilemap, lib.rs
/// A cell holding this draws nothing. A tile set holds at most `EMPTY_TILE` tiles.
pub const EMPTY_TILE: TileId = TileId::MAX;
pub const FLIP_X: u8 = 1; pub const FLIP_Y: u8 = 2; pub const FLIP_DIAGONAL: u8 = 4;
pub struct TileSet { /* … */ #[serde(default)] pub margin: u32, #[serde(default)] pub spacing: u32 }
pub struct TileLayer { pub width: u32, pub height: u32, pub tiles: Vec<TileId>,
                       /// Empty, or one flip byte per tile (diagonal first, then x, then y).
                       #[serde(default)] pub flips: Vec<u8> }
impl TileLayer { pub fn flip(&self, col: i32, row: i32) -> u8;
                 pub fn set_flip(&mut self, col: i32, row: i32, flip: u8) -> bool; }
pub struct TileDraw { pub col: i32, pub row: i32, pub tile: TileId, pub x: i32, pub y: i32,
                      pub set: u16, pub flip: u8 }
pub struct MapLayer { /* … */ #[serde(default)] pub tileset: u16,
                      #[serde(default)] pub offset: (i32, i32), #[serde(default)] pub hidden: bool,
                      #[serde(default)] pub properties: BTreeMap<String, PropertyValue> }
impl TileMap {
    /// As `visible`, each layer drawn with `sets[layer.tileset]`; hidden layers and layers
    /// whose set is missing draw nothing.
    pub fn visible_sets(&self, sets: &[TileSet], view: PixelRect, origin: (i32, i32), tick: u64,
                        pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
}
/// A grid of small values beside the tiles (LDtk's IntGrid), for collision or game data.
pub struct ValueLayer { pub name: String, pub width: u32, pub height: u32,
                        pub cell_width: u32, pub cell_height: u32, pub offset: (i32, i32),
                        pub values: Vec<u8>, pub hidden: bool,
                        pub properties: BTreeMap<String, PropertyValue> }
impl ValueLayer { pub fn get(&self, col: i32, row: i32) -> Option<u8>; pub fn to_cell_grid(&self) -> CellGrid; }
pub const MAP_ASSET_VERSION: u16 = 1;
/// One cooked map: its tile sets, layers, value layers, objects and properties.
pub struct TileMapAsset { pub version: u16, pub tile_width: u32, pub tile_height: u32,
                          pub width: u32, pub height: u32, pub tilesets: Vec<TileSet>,
                          pub map: TileMap, pub values: Vec<ValueLayer>,
                          pub properties: BTreeMap<String, PropertyValue> }
impl TileMapAsset { pub fn validate(&self) -> Result<(), TilemapError>;
                    pub fn from_ron(text: &str) -> Result<Self, TilemapError>;
                    pub fn to_ron(&self) -> String; }

// euc_tilemap, objects.rs
pub enum ObjectShape { Point, Rect { width, height }, Polygon { points },
    /// The ellipse inside a `width` × `height` box from the anchor; solid as a 16-gon.
    Ellipse { width: f32, height: f32 },
    /// An open path; it holds nothing and cannot be solid.
    Polyline { points: Vec<(f32, f32)> },
    /// A tile drawn as an object, its box anchored at the top-left like a rectangle.
    Tile { set: u16, tile: TileId, flip: u8, width: f32, height: f32 } }
pub struct ObjectLayer { /* … */ #[serde(default)] pub hidden: bool,
                         #[serde(default)] pub properties: BTreeMap<String, PropertyValue> }

// euc_tilemap_cook
pub enum MapFormat { Tmx, Tmj, Ldtk }
impl MapFormat { pub fn from_path(path: &str) -> Option<Self>; }
/// The game's marks. A mark matches a tile's or object's class (Tiled), an entity's
/// identifier or tag or a tile's enum tag (LDtk), a layer's or its groups' name or class, or a
/// bool property or field set true.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportOptions {
    pub tile_flags: BTreeMap<String, u32>,  // mark -> flag bits ORed onto the tile
    pub solid: BTreeSet<String>,            // marked objects are solid
    pub see_through: BTreeSet<String>,      // marked solid objects let rays through
    pub above: BTreeSet<String>,            // marked layers get order 1 (above sprites)
    pub tick_hz: u32,                       // ticks per second for animation frames (60)
}
pub struct Imported { pub asset: TileMapAsset, pub warnings: Vec<String> }
#[derive(Debug, Error)] #[error("{path}: {message}")]
pub struct ImportError { pub path: String, pub message: String }
/// The other files a map needs, as content paths: Tiled's external tile sets, the `.ldtkl`
/// file of an LDtk level.
pub fn dependencies(format: MapFormat, path: &str, bytes: &[u8], level: Option<&str>)
    -> Result<Vec<String>, ImportError>;
pub fn import_tiled(path: &str, bytes: &[u8], files: &BTreeMap<String, Vec<u8>>,
                    options: &ImportOptions) -> Result<Imported, ImportError>;
pub fn ldtk_levels(bytes: &[u8]) -> Result<Vec<String>, ImportError>;
pub fn import_ldtk(path: &str, bytes: &[u8], level: &str, files: &BTreeMap<String, Vec<u8>>,
                   options: &ImportOptions) -> Result<Imported, ImportError>;
/// The cook step `euc.tilemap.import`: keyed on the map, its files, the level and the options.
pub struct MapCooker<'a> { /* runner */ }
impl<'a> MapCooker<'a> {
    pub fn new(runner: &'a StepRunner) -> Self;
    pub fn cook(&self, path: &str, level: Option<&str>, options: &ImportOptions,
                read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<CookedMap, ImportError>;
    /// Cooks twice past the cache, one worker and several; true when the bytes match.
    pub fn double_cook(&self, path: &str, level: Option<&str>, options: &ImportOptions,
                       read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<bool, ImportError>;
}
pub struct CookedMap { pub bytes: Vec<u8>, pub warnings: Vec<String>, pub cache_hit: bool }
```

**Mapping.**
- *Cells.* Tiled's gid 0 and an LDtk cell with no tile are `EMPTY_TILE`. A gid's flip bits
  become `FLIP_X`, `FLIP_Y` and `FLIP_DIAGONAL`; LDtk's `f` gives x and y. A Tiled layer
  that uses tiles of several sets becomes one `MapLayer` per set, in set order, with the
  same name; an LDtk layer whose cells stack several tiles (auto-layers do) becomes one
  `MapLayer` per stacking depth.
- *Layers.* Order 0 for every layer, in the source's bottom-to-top order (`push` keeps it),
  and order 1 for a layer the game marks `above`. Tiled groups are flattened: names joined
  by `/`, offsets added, parallax multiplied, hidden if any parent is, properties merged
  with the child's winning. Offsets are whole pixels (a fraction is rounded, with a
  warning). Infinite Tiled maps keep each layer's chunk bounds as the layer's offset. Image
  layers and text objects are skipped with a warning.
- *Tile sets.* Each source set is one `TileSet` with its image path resolved against the
  file that names it (a path that leaves the content root is refused), margin, spacing,
  flags from the game's marks on each tile, and animations: each frame's duration becomes
  ticks at `tick_hz`, and frames of different lengths are repeated so one
  `ticks_per_frame` fits them all (at most 1024 frames). Tile sizes must equal the map's
  grid; image-collection sets are refused.
- *Objects.* Tiled objects keep their ids; LDtk entities are numbered from 1 in layer and
  file order, named by their `iid`, with entity references inside the level as
  `PropertyValue::Object`. LDtk's pivot moves the anchor to the box's top-left; a Tiled tile
  object's bottom-left anchor moves to the top-left through its rotation. Colours, files
  and enums are text; LDtk points and arrays become `key.x`, `key.y` and `key.0`, `key.1`, …;
  Tiled class properties become `key.member`.
- *Encodings.* TMX tile data as CSV, XML `<tile>` elements, or base64 raw, zlib, gzip or
  zstd; TMJ as arrays or base64 likewise. Isometric, staggered and hexagonal maps are
  refused.

**Steps.**
1. Expand this WP; set it to `doing`.
2. `euc_tilemap`: the empty tile, flips, margin and spacing, `TileDraw::set` and `flip`,
   `MapLayer` and `ObjectLayer` fields, `visible_sets`, the three object shapes (validate,
   outline, bounds, contains, blockers), `ValueLayer` and `TileMapAsset`.
3. `euc_tilemap_cook`: a small XML reader (elements, attributes, text, CDATA, comments, the
   five entities and character references; depth and size limits), base64, gzip framing
   over `miniz_oxide`'s inflate with a size limit, the Tiled model read from XML and JSON
   into one shape, then one conversion; the LDtk reader; the cook step.
4. Limits checked before allocation: 64 MiB per file, 16 M cells per layer and 64 M per
   map (counting the layers a split or a stack makes), 4096 layers, 1 M objects, 256 tile
   sets.
5. Tests make every fixture by hand in the test source; no downloaded maps, no game's
   content.

**Tests.** `euc_tilemap`: `empty_cells_draw_nothing`, `flips_reach_the_draws`,
`margin_and_spacing_move_source_rects`, `visible_sets_draws_each_layer_with_its_set`,
`layer_offsets_and_hidden_layers`, `ellipses_polylines_and_tile_objects`,
`a_map_asset_round_trips_and_validates`, `older_maps_and_sets_read_back`.
`euc_tilemap_cook/tests/tiled.rs`: `a_tmx_map_imports_layers_sets_and_objects`,
`tmj_and_tmx_of_the_same_map_give_the_same_asset`, `every_tile_encoding_gives_the_same_cells`
(CSV, XML, base64 raw, zlib, gzip, zstd), `flip_bits_become_flips`,
`a_layer_using_two_sets_is_split`, `groups_flatten_offsets_and_parallax`,
`infinite_maps_keep_their_chunk_bounds`, `external_tile_sets_are_read_and_paths_resolved`,
`animations_convert_to_ticks`, `marks_set_flags_solids_and_above_layers`,
`tile_objects_move_their_anchor`, `unsupported_maps_are_refused_with_a_reason`,
`the_cooked_asset_reads_back`.
`tests/ldtk.rs`: `an_ldtk_level_imports_tiles_values_and_entities`,
`auto_layer_stacks_become_layers`, `entity_pivots_and_references`,
`external_levels_are_read`, `bad_levels_are_refused_with_a_reason`. `tests/robustness.rs`:
`the_fixtures_import`, `random_and_mutated_files_never_panic` (seeded truncations, byte
flips and random bytes over each fixture, as APIPE-03 does),
`sizes_past_the_limits_are_refused_before_allocating`.
`tests/cook.rs`: `the_cook_step_repeats_bytes_and_hits_the_cache`,
`a_changed_tile_set_misses_the_cache`.

**Settings.** None. Which tiles carry which flags, which objects are solid and the tick rate
are the game's import options, like its `CellClasses`, not engine settings.

**Done when.** `cargo test -p euc_tilemap -p euc_tilemap_cook -p euc_gameplay_topdown -p euc_iso`;
`cargo run -p xtask -- check-deps`, `check-server`, `check-plan`, `check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No game names in either crate, and the engine reads no property key: every key is
the game's mark. Import is deterministic (no `HashMap`, no clock; the double cook passes).
Every size is checked before it is allocated, and no input panics. Maps and tile sets saved
before this change read back and draw the same.

**Built.** As above: `euc_tilemap_cook` (`lib.rs`, `xml.rs`, `data.rs`,
`props.rs`, `tiled.rs`, `ldtk.rs`, `cook.rs`, and `tests/tiled.rs`, `ldtk.rs`, `cook.rs`,
`robustness.rs`), and in `euc_tilemap` the new `asset.rs` and `asset_tests.rs` with the
additions to `lib.rs` and `objects.rs`. Every earlier `euc_tilemap` test passes unchanged
apart from the two `TileDraw` literals, which gained `set` and `flip`. No setting.

Provisional on: TILE-02 (review), whose object layers this fills; APIPE-02 is done.

Choices made here, and why:
- **A module cook crate, not the asset pipeline.** The pipeline is L1 and cannot see
  `euc_tilemap` (L3), so the import is the tilemap module's cook side, `euc_tilemap_cook` at
  L3, a cook step through `euc_ddc` like `euc_terrain_cook`'s. Games load the cooked map with
  `euc_tilemap` alone, and parsers never ship in a game.
- **The runtime types grew instead of the import dropping data.** Empty cells, flips,
  spaced sheets, several sets per map, offsets, hidden layers and layer properties are what
  every real Tiled map uses. `EMPTY_TILE` is `TileId::MAX`, so a set now holds at most
  65,535 tiles instead of 65,536; every addition has a serde default and is not written when
  unused, so older RON reads back and writes the same.
- **A layer that uses several sets becomes one layer per set**, each with the same name and
  order, rather than a per-cell set index, so `TileLayer` stays one `u16` per cell and
  `TileMap::visible` with one set behaves as before.
- **Marks, not property keys.** The engine reads no property: `ImportOptions` lists the
  game's marks for flags, solids, see-through solids and above-sprite layers. Animation
  durations become ticks at the game's `tick_hz`; frames of uneven lengths are repeated to one
  `ticks_per_frame` (at most 1024 frames), because `TileAnimation` has one frame length.
- **Own parsing, one new crate.** A ~300-line XML reader and base64 by hand; JSON through
  `serde_json`, already in the workspace. `miniz_oxide` 0.8 (MIT OR Zlib OR Apache-2.0,
  already in the lock through `png` and `exr`) inflates zlib and gzip data; gzip framing and
  its CRC are checked by hand. zstd goes through `euc_compress`.
- **Cooked format is RON** (`TileMapAsset::to_ron`), like `TileSet`: readable, diffable and
  deterministic; a binary form can follow if maps grow large.
- **Deterministic.** `BTreeMap`s only, no clock; tile-object rotations use
  `euc_math::det::{sin, cos}`; the step's double cook passes.
- **Tiled objects keep their ids**; ids missing (old maps) get the next free ones. LDtk
  entities are numbered from 1 in layer and file order and named by their `iid`; references
  to entities in the level become `PropertyValue::Object`, others stay the target's `iid` as
  text.

Still open:
- Autotile rules: LDtk's computed auto-layer tiles import as tiles, but its rules and Tiled's
  Wang sets do not; the engine has no autotile model yet.
- Tiled object templates (`.tx`, `.tj`) and image-collection tile sets are refused (the
  latter only when a cell or object uses one); text objects and image layers are skipped
  with a warning; layer opacity and tint are not kept; per-tile collision shapes in Tiled
  sets are not imported.
- LDtk layer parallax is not imported (the sign convention needs a check against the
  editor); auto-layer tiles off the grid (rule offsets) are skipped with a warning; a level
  whose tile layers use different grid sizes is refused.
- zstd tile data decodes only within `euc_compress`'s 128 KiB window, so a large layer
  saved with zstd is refused; CSV, zlib and gzip have no such limit.
- Isometric, staggered and hexagonal Tiled maps are refused: `TileMap` draws orthogonal
  grids only.
- No `eucalyptus-cook` subcommand calls `MapCooker` yet; a game's cook or TILE-04's tools
  call it.

Person check:
- (Delegated, Decision Maker, 2026-12-08: approved as architect, batch43-ruling-a A4.) `engine/layers.ron` (protected): the new crate `euc_tilemap_cook` at L3 and the peer edge
  `("euc_tilemap_cook", "euc_tilemap")`.
- (Delegated: accepted, A4.) The module spec's Out of scope line moves map import from the asset pipeline to this
  module's cook crate, for the layer reason above.
- (Delegated: approved, A4.) The new direct dependency `miniz_oxide` 0.8 (already in the lock).
- (Delegated: accepted, A4.) `EMPTY_TILE` lowers a tile set's limit from 65,536 to 65,535 tiles.
- (Delegated, Decision Maker, 2026-12-08: met by the base ci, which ran cargo-deny and Miri; the board line is moot.) cargo-deny and Miri were not run (not installed in the container); the `eucalyptus` MCP
  server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A4, #722 (`76ba3f30`) read on main; the parsers cleared (security, delegated); the `layers.ron` row and peer edge approved (architect, delegated); record `reviews/done-sweep/TILE-03.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### TILE-04 Agent surface and paint tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02 | done |

**Scope.** `tilemap_*` tools to read and paint layers with contract tests, and a tile paint tool in the
world editor.

**Spec.** What to build item 7.

**Expanded (2026-12-10, against `main` at `27d5596`).** Engine side only: the world editor's
paint tool is the studio's and is filed there. `euc_tilemap` gains a `tools` feature (optional
`euc_agent_surface` without `host`, and `serde_json`; build README rule 12) holding
`TilemapSurface` in `src/agent_surface.rs`, registered by `euc_engine_mcp`. No map file
convention existed, so the tools set one: a cooked map is a `TileMapAsset` as RON in a
`.tilemap.ron` file under the project root, named by its path. Tools: `tilemap_list`,
`tilemap_info`, `tilemap_read` (a rectangle of a tile or value layer, at most 4,096 cells),
`tilemap_paint` (`asset.write`; cells or a fill, at most 65,536, whole-map validation before an
atomic write, the changed cells returned as they were for undo, `dry_run`) and
`tilemap_validate`. Paths stay under the root.

**Tests.** `src/agent_surface_tests.rs`: the contract of every tool, list/info/validate,
paths kept in the project, reads with empty cells as `null` and clipped rectangles, the read cap,
paint and paint-back restoring the map, fills and value layers, a refused paint leaving the file
byte for byte, and `asset.write` required; `euc_engine_mcp`'s `tests/contract.rs` over every
served tool.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo test -p euc_engine_mcp
--test contract`; `cargo run -p xtask -- ci`.

**Built.** As expanded above. Still open:
- The world editor's tile paint tool (studio).
- Object editing on the agent surface (the tools read object layers' names and counts only).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 6: MARK WITH FILING (TILE-13, the map read and write through the opened handle); built in #989 (`bebf71f32`); security retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### TILE-13 The tilemap tools read and write through the opened file

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TILE-04 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-e-ruling.md` row 6 (TILE-04's security read).
`read_map` in `euc_tilemap/src/agent_surface.rs` checks a map's size on its path and then opens
it blocking, so a FIFO named `*.tilemap.ron` under the project root hangs `tilemap_info`, `read`,
`paint` and `validate`, and the size check and the read need not be of the same file (VOX-15
fixed the same defect in the voxel tools; PROC-12 applied that fix). `write_map` writes its temp
file `.<name>.<pid>.tmp` with `fs::write`, which follows a link at that name and truncates its
target, so a link planted there makes a paint write outside the root.

**Read first.** `euc_tilemap/src/agent_surface.rs` (`read_map`, `write_map`, `resolve`); VOX-15's `read_regular` in `euc_voxel_bake/src/agent_surface.rs`; `src/agent_surface_tests.rs`.

**Change.** `engine/crates/world/euc_tilemap/src/agent_surface.rs`, `src/agent_surface_tests.rs`, `Cargo.toml` (`libc` under `tools`, as `euc_voxel_bake` has it).

**API.** None: both functions are private.

**Steps.**
- Read as VOX-15's `read_regular` does: on unix open with `O_NOFOLLOW | O_NONBLOCK`, refuse
  `ELOOP` and anything whose opened handle is not a regular file, check the size on the handle,
  and keep the read bounded at `MAX_MAP_BYTES + 1`.
- Create the temp file with `OpenOptions::create_new(true)` (and `O_NOFOLLOW` on unix), so an
  existing name, link or not, is refused, not followed; remove it if the write or the rename fails.

**Tests.** In `src/agent_surface_tests.rs` (unix): a FIFO map is refused without blocking by
each reading tool; a link at the temp name makes a paint fail and leaves the link's target byte
for byte; the existing tests pass.

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo run -p xtask -- ci`.

**Review.** The size check and the read are on one handle; the temp file is never followed or truncated; no `unsafe` (the crate forbids it).

**Spec.** [tilemap.md](../../modules/world/tilemap.md) (Agent surface); VOX-15 in
[voxel.md](../rendering/voxel.md).

**Built (review).** `read_map` (`euc_tilemap/src/agent_surface.rs`) opens the map once, on unix with `O_NOFOLLOW | O_NONBLOCK`, refuses `ELOOP` and any handle that is not a regular file ("the map is not a regular file"), checks the size on the handle and reads at most `MAX_MAP_BYTES + 1`. `write_map` creates its temp file with `create_new(true)` and, on unix, `O_NOFOLLOW`, so a name already there is refused, not followed; the temp file is removed if the write, the sync or the rename fails. The `tools` feature gains `libc` (already in the workspace, as `euc_voxel_bake`'s). Tests (unix): `a_fifo_map_is_refused_without_blocking` (info, read, paint and validate each refuse a FIFO within 10 s; the listing never opens it) and `a_link_at_the_temp_name_fails_the_paint_and_spares_its_target`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 18: MARK; built in #1078 (`29934cdd2`). Retro read. `a_fifo_map_is_refused_without_blocking` and `a_link_at_the_temp_name_fails_the_paint_and_spares_its_target` pass; no `unsafe` (the crate forbids it). Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### TILE-05 Chunked streamed layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TILE-02, IO-02 | done |

**Scope.** Layers split into chunks that stream through `euc_io`, for maps larger than memory.

**Spec.** What to build item 6; Evolution path v2.

**Ruling.** `reviews/tile05-ruling.md` (Decision Maker, delegated, 2026-12-18) fixed the design:
not through world partition; a fixed chunk size per map chosen at cook time; one new file,
`MTCH` version 1 (`.tilechunks`), read by byte range through `euc_io` as virtual textures read
their pages; a read-only `StreamedTileMap` that draws exactly as `TileMap` does where resident;
collision fed from the same chunks inside TILE-15's `load` callback; and the simulation held on
`ready` so load timing never reaches it. Follow-ups filed as TILE-16 to TILE-19.

**Built (review).** As the ruling, in `euc_tilemap` (which now depends on `euc_io`, L3 to L1)
and `euc_tilemap_cook`:
- `src/chunked.rs`: `ChunkOptions` (`chunk_cells` 16 to 256, a power of two, default 32;
  `min_layer_cells`, default 65,536), `LayerRef`, `ChunkKey` (ordered by layer, row, column),
  `StreamedLayer`, `write_chunked` and `ChunkedMap` (`HEADER_BYTES`, `prefix_len`, `decode`,
  `asset`, `chunk_cells`, `streamed`, `streamed_layer`, `chunk_range`, `data_end`,
  `load_whole`). Tile layers with parallax `(1.0, 1.0)` and value layers whose cells are the
  map's tiles stream when they hold at least `min_layer_cells` cells; the rest stays in the
  meta. The reader checks sizes before it allocates and refuses a wrong magic, a newer version,
  reserved bytes set, a chunk size outside the rules, tables that do not match the layers' sizes
  or the meta (including a streamed layer with parallax or value cells of another size), a
  length that is neither 0 nor the chunk's size, offsets that overflow, overlap the tables or
  each other or run past the file, streamed layers past 16 M cells or past 64 M together, and a
  chunk holding a tile past its set or a flip above 7. The meta is checked as
  `TileMapAsset::validate` checks it (`validate_streamed`), with streamed layers' cells absent.
- `src/chunk_io.rs`: `ChunkSource`, `IoChunkReads` / `IoChunks` (`IoSource::Path` ranges,
  `StreamCategory::World`, tag `TILE_CHUNK_TAG` `"tile.chunk"`, `Deadline::Asap`, `Visible`
  when urgent and `Near` otherwise), `MemoryChunkSource` (seeded delays, failures by offset, a
  log of requests), `ChunkedMapOpen` (header then prefix, `Critical`, polled) and
  `ChunkedMap::open` (waits, in a `LoadingScope`).
- `src/tile_stream.rs`: `StreamMargins`, `CellRead`, `TileStreamChanges`, `TileStreamStats`,
  `StreamedTileMap` (`new`, `map`, `margins`, `is_resident`, `apply_setting`, `update`,
  `visible_sets`, `tile`, `value`, `ready`, `value_cells`, `tile_cells`, `stats`). `update` runs
  the ruling's four steps; a chunk whose read arrives after it has left every unload area is let
  go in step 1 rather than listed loaded and dropped in the same update. Empty chunks become
  resident without a read and take no request slot. `TileMap::visible_sets` and the streamed
  draw share one per-layer loop (`draw_layers_with`, over `TileLayer::each_visible`), so
  `TileMap`'s output is unchanged.
- Settings `tile.stream_budget_mb` and `tile.stream_max_requests` (section Streaming, live);
  `apply_setting` also forwards `tile.animate` to the map's draw.
- `euc_tilemap_cook`: `MapCooker::cook_chunked` and `double_cook_chunked`, the step
  `CHUNKS_STEP` `"euc.tilemap.chunks"` at `CHUNKS_STEP_VERSION` 1, keyed on the import's inputs
  and a `chunks` input (the options as RON).
- `euc_asset_pipeline`: `AssetFormat::TileChunks` (`.tilechunks`, data, not imported),
  `euc_asset_db::types::TILE_CHUNKS` `"euc.tilemap.chunks"`, importer `tilechunks` at
  `TILE_CHUNKS_IMPORTER_VERSION` 1, packed as written; `Content::read` gives it whole.

**Tests.** `src/chunked_tests.rs`: `chunked_map_round_trips_to_the_asset`,
`writing_is_deterministic_and_empty_chunks_take_no_bytes`,
`small_and_parallax_layers_stay_in_the_meta`, `the_prefix_reads_in_two_steps`,
`newer_versions_are_refused`, `hostile_headers_and_tables_are_refused` (named refusals and
3,000 seeded damages); the `tilemap_chunks` fuzz target in `tests/fuzz.rs`.
`src/tile_stream_tests.rs`: `streamed_draw_equals_the_whole_map_when_resident`,
`missing_chunks_draw_nothing_and_read_not_resident`,
`loads_go_nearest_first_within_max_requests`,
`chunks_past_the_unload_margin_drop_and_their_reads_cancel`,
`the_budget_evicts_the_farthest_unwanted_chunk_and_never_a_wanted_one`,
`failed_reads_are_reported_and_retried_after_leaving`,
`ready_holds_until_every_chunk_under_the_area_is_resident`, `streamed_settings_apply`,
`io_chunk_reads_read_ranges_through_euc_io` (a `MemoryMount` and a `DirMount`, inline and on IO
threads), `a_walk_is_the_same_whatever_the_load_timing` (600 ticks of `move_circle` over
`StreamedRegions` fed by `value_cells` under the hold rule, at 0 delay and two seeded delay
scripts, bit for bit equal to each other and to a world fed from the whole map).
`euc_tilemap_cook` `tests/cook.rs`: `chunked_cook_is_cached_and_double_cooks`,
`chunked_cook_equals_import_then_write_chunked`. `euc_asset_pipeline`:
`a_package_carries_tile_chunks`. Budget: `tests/bench_streamed_draw.rs`,
`bench_streamed_draw_1080p` (0.67 ms median on the build container, optimised; target 1 ms,
hard limit 4 ms).

**Done when.** `cargo test -p euc_tilemap -p euc_tilemap_cook -p euc_gameplay_topdown -p
euc_iso`; `cargo test -p euc_asset_pipeline a_package_carries_tile_chunks`; `cargo run -p xtask
-- check-settings`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** `TileMap`'s draw output is unchanged; no simulation path reads a chunk without the
`ready` hold; the reader refuses before it allocates; no query allocates per cell beyond its
output.

Still open:
- The full `cargo run -p xtask -- ci` was not run by the implementer (the build container has
  four cores); the WP's own tests, clippy and the named xtask checks were.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1109. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### TILE-06 Collision grid: chunks, blockers and queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | — | done |

**Goal.** A 2D game moves circles through a grid world, casts rays and checks sight against it,
and reads speed and path costs from it, without writing its own DDA: the cells come from an image
channel or a tile layer, the meaning of each cell value is the game's table, the world loads and
drops chunks as the camera moves, and solid boxes that are not in the image (a tower sprite, a
footprint across a chunk edge) sit beside the cells.

**Read first.** `euc_tilemap/src/lib.rs` (`TileLayer`, `TileSet::flags`); the tilemap spec's
What to build items 4 and 6; `euc_math` 2D types; APIPE-16 (data images). Background (optional,
outside this repository): the requesting game's notes; this WP is complete without them.

**Change.** The tilemap module spec first: Purpose and scope, Out of scope and What to build take
the resolution note in `reviews/2d-engine-recommendations-decision.md` §6 note 2, and the Depends
on field becomes `euc_math`. New `euc_tilemap/src/collision.rs`, re-exported from `lib.rs`; `euc_tilemap/Cargo.toml`
gains `euc_math` (L0, no layer change); the tilemap spec's Implementation status and module rules;
`progress.md` row 14a. TILE-02 keeps object layers and loses "per-tile collision" to this WP.

**API.**

```rust
/// What one cell value means. The game fills the table; the engine names no classes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellClass {
    /// Bodies cannot enter the cell.
    pub solid: bool,
    /// Rays and sight stop at the cell. Usually the same as `solid`.
    pub blocks_rays: bool,
    /// Speed multiplier for a body whose centre is on the cell.
    pub speed: f32,
    /// What crossing the cell costs a path; `None` keeps paths out.
    pub path_cost: Option<f32>,
}
impl CellClass {
    pub const SOLID: Self;  // solid, blocks rays, speed 0, no path
    pub const OPEN: Self;   // not solid, speed 1, path cost 1
}

/// The classes of the 256 cell values. Every value starts `SOLID`, so an unknown value fails
/// closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellClasses { /* 256 classes; serialised as a map of the values that differ from SOLID */ }
impl CellClasses {
    pub fn new() -> Self;
    pub fn set(&mut self, value: u8, class: CellClass) -> &mut Self;
    pub fn get(&self, value: u8) -> CellClass;
}

/// One rectangle of cell values, row-major, rows growing down.
#[derive(Clone, Debug, PartialEq)]
pub struct CellGrid { pub width: u32, pub height: u32, cells: Vec<u8> }
impl CellGrid {
    pub fn filled(width: u32, height: u32, value: u8) -> Self;
    /// One channel (0 R, 1 G, 2 B, 3 A) of tightly packed RGBA8.
    pub fn from_channel(width: u32, height: u32, rgba: &[u8], channel: usize) -> Result<Self, TilemapError>;
    /// A tile layer, each tile's value from its flags.
    pub fn from_layer(layer: &TileLayer, set: &TileSet, value: impl Fn(u32) -> u8) -> Self;
    pub fn get(&self, col: i32, row: i32) -> Option<u8>;
    pub fn set(&mut self, col: i32, row: i32, value: u8) -> bool;
}

/// A solid oriented box beside the cells.
/// `angle` in radians from +x toward +y; `add_blocker` turns it into axes once with `euc_math::det`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocker { pub center: Vec2, pub half_extents: Vec2, pub angle: f32, pub blocks_rays: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockerId(/* index and generation */);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved { pub pos: Vec2, pub blocked: bool, pub normal: Option<Vec2> }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit { pub distance: f32, pub point: Vec2, pub normal: Vec2 }

/// Cells in world metres (x right, y down), in chunks of `chunk` cells keyed by chunk
/// coordinate, plus blockers. Cells in a chunk that is not loaded read as `outside`.
pub struct CollisionWorld { /* classes, cell size, chunk size, BTreeMap of chunks, blockers */ }
impl CollisionWorld {
    pub fn new(classes: CellClasses, cell_size: f32, chunk: (u32, u32), outside: u8) -> Self;
    /// One map as the only chunk, at the origin.
    pub fn single(classes: CellClasses, cell_size: f32, grid: CellGrid, outside: u8) -> Self;
    pub fn insert_chunk(&mut self, key: (i32, i32), grid: CellGrid) -> Result<(), TilemapError>;
    pub fn remove_chunk(&mut self, key: (i32, i32)) -> Option<CellGrid>;
    pub fn add_blocker(&mut self, blocker: Blocker) -> BlockerId;
    pub fn remove_blocker(&mut self, id: BlockerId) -> bool;
    pub fn classes(&self) -> &CellClasses;
    pub fn cell_at(&self, pos: Vec2) -> (i32, i32);
    pub fn cell_center(&self, cell: (i32, i32)) -> Vec2;
    pub fn value(&self, cell: (i32, i32)) -> u8;
    pub fn class_at(&self, pos: Vec2) -> CellClass;
    /// Path cost of a cell; `None` when its class has none or a blocker covers its centre.
    pub fn path_cost(&self, cell: (i32, i32)) -> Option<f32>;
    /// Moves a circle by `delta`, sliding along what it touches, in steps no longer than half
    /// its radius so it never passes through a one-cell wall.
    pub fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved;
    pub fn raycast(&self, origin: Vec2, dir: Vec2, max_distance: f32) -> Option<RayHit>;
    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool;
}
```

**Steps.**
1. `CellClass`, `CellClasses` and `CellGrid` with their constructors; `from_channel` checks the
   buffer size and channel.
2. `CollisionWorld`: chunk storage in a `BTreeMap`, chunk size checks on insert, global cell
   coordinates by floor division, `outside` for missing chunks. Blockers in a slot vector with
   generations.
3. Raycast: grid DDA over cells whose class blocks rays, from the origin's cell, against blockers
   by ray-versus-oriented-box, nearest hit wins; the normal is the crossed cell face or the box
   face. Box axes come from `euc_math::det::{sin, cos}` once per blocker. Queries use only + − ×
   ÷ and `sqrt`.
4. `move_circle`: sub-steps of at most `radius / 2`; per sub-step, move x then y, and resolve
   against the solid cells the circle overlaps and the blockers by pushing out along the least
   penetration; report the last contact normal. A move needs at most 64 sub-steps. A longer
   `delta` is clamped to that length with `blocked` set, and a `debug_assert!` fires.
5. Everything on the fixed tick: no hashing, no clock, no allocation in queries.

**Tests.** `from_channel_reads_one_channel_exactly` (every byte value); `unknown_values_are_solid`;
`missing_chunks_read_as_outside`; `chunks_insert_and_remove`; `move_circle_slides_along_a_wall`;
`move_circle_does_not_tunnel` (a step ten cells long against a one-cell wall);
`move_circle_stops_at_a_rotated_blocker`; `slow_cells_scale_speed`;
`raycast_hits_the_first_solid_cell_with_its_normal`; `raycast_hits_a_blocker`;
`raycast_misses_return_none`; `sight_ignores_cells_that_do_not_block_rays`;
`path_cost_skips_cells_under_blockers`; `queries_repeat_exactly` (the same sequence twice gives
bit-identical positions); `from_layer_uses_tile_flags`; `move_circle_clamps_an_overlong_step`;
`classes_round_trip_through_ron`. All maps are generated in the tests.

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap`; `cargo clippy -p euc_tilemap -- -D warnings` (the
crate is shared, so the determinism lints apply); `cargo run -p xtask -- check-server`;
`cargo run -p xtask -- ci`.

**Review.** No game's class names (walk, slow, water) in the crate; queries do not allocate;
unknown values and missing chunks fail closed; `move_circle` never ends inside a solid cell in the
tests. The spec calls these kinematic queries; nothing here is a rigid-body engine.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B9; record `reviews/done-sweep/TILE-06.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TILE-07 A spatial index for blockers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | TILE-06 | done |

**Scope.** `CollisionWorld`'s `move_circle`, `raycast`, `line_of_sight` and `path_cost` scan
every blocker, and `path_cost` runs once per cell during a search, so a map with hundreds of
props as blockers is slow. Keep a list of blocker slots per collision chunk (the grid is already
chunked), updated on add, move and remove, and query only the chunks a shape, ray or cell
touches, in slot order so results do not change. Tests: every existing collision test passes
unchanged; a randomised comparison against the linear scan on a seeded map; a budget in
`euc_verify` for `path_cost` with 500 blockers.

**Spec.** The tilemap spec's collision section; `collision.rs`.

**Built (review).**
- **Buckets, not chunks.** The index uses square buckets of `INDEX_BUCKET_CELLS` (8) cells
  rather than the collision chunks: a map loaded with `CollisionWorld::single` is one chunk, so
  indexing by chunk would not help the common 2D case. A blocker is listed in every bucket its
  bounds cover (padded by 1% of a cell); one covering more than 256 buckets goes in a list every
  query tests, so a huge box cannot fill thousands of buckets.
- **Move.** `move_blocker(id, blocker)` is new: it re-lists the blocker and keeps its id.
- **Same results.** `path_cost` reads one bucket; contacts read the buckets a circle's bounds
  cover, each blocker once; rays walk buckets along the ray, clipped to the indexed area, and
  stop when a bucket starts past the nearest hit. Equal depths and distances go to the lower
  slot, so results equal the slot-order scan wherever the buckets are visited from.
- **Tests:**
  - every existing collision test, unchanged;
  - a seeded comparison against the scan (a test-only copy with every blocker in the
    tested-by-all list): 4 streamed 64 × 64 maps with 320 blockers, copies, huge boxes,
    removals, moves and reused slots, and 1,500 rays, sight lines, path costs and circle moves
    each, including rays along bucket edges and through bucket corners;
  - ties across buckets for rays and contacts, which fail if the slot rule is dropped;
  - the index after moves, removals, a stale id and a huge box.
- **Budget.** `bench_path_cost_500_blockers` (`tests/bench_path_cost.rs`) calls `path_cost` on
  every cell of a 128 × 128 map with 500 blockers: 1.4 ms median optimised here, against a
  2 ms target and 10 ms hard limit in the spec's new Performance budgets table, with the
  baseline from `budgets-sync --write`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A5, with its qa-lead baseline approval cited from `reviews/tile07-pr347-review.md`:17; record `reviews/done-sweep/TILE-07.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### TILE-08 Exploration masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

**Scope.** Fog of war and "seen" maps are common across genres and each 2D game writes its own.
Add `ExploreMask`: a chunked grid of 0..=255 values at a chosen cell size, `reveal_circle(center,
radius, falloff)` that only raises values, optional line-of-sight through the collision grid,
`value_at`, chunk iteration of changed chunks since a mark (so a renderer uploads only those), and
snapshot and restore for saves. It is data only; drawing it (a dither, a darkening) is the game's
or the canvas's job. Tests: values never fall, a wall stops a sight-limited reveal, changed-chunk
tracking, a snapshot round trip.

**Spec.** The tilemap spec's visibility queries and collision section.

**Built (review).** `explore.rs`, with `TilemapError::Explore` for bad layouts and snapshots.
- **Change counter.** A chunk records the mask's counter when it last changed. `mark` returns
  the counter and then bumps it, so `changed_since(mark)` is a filter over the chunks, in key
  order.
- **Sight test.** "Optional line of sight" is a second method, `reveal_visible(.., &world)`. It
  raycasts to the cell's nearest point, pulled 1% of a cell inside, and accepts a hit within two
  insets of the end, so wall faces count as seen.
- **Restore.** `restore` treats every chunk as changed from `ExploreMark::START`. A mark from
  before the load does not carry over.
- **Tests:**
  - a falloff value checked by hand, negative chunks, and bad input;
  - values never fall under weaker or overlapping reveals, and a later hard reveal raises a soft
    edge;
  - a wall column: face seen, behind it not, and seen without sight;
  - changed-chunk tracking across marks, with re-reveals changing nothing;
  - a RON snapshot round trip, plus refused wrong-size and repeated chunks.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the TILE-08 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### TILE-09 Arc and cone overlap queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | TILE-07 | done |

**Scope.** Melee and area attacks ask "what is in this arc in front of me". Add `overlap_circle`
and `overlap_arc(origin, facing, half_angle, radius)` over blockers (through TILE-07's index),
returning blocker ids in slot order, with an option to drop those behind a wall by
`line_of_sight`. Tests: inside, outside and edge cases for the angle and radius, wall
occlusion, deterministic order. Built over the game's moving bodies (`Body`, `Sector`) instead of
blockers; accepted, `reviews/done-sweep/batch13-ruling-c.md` C2.

**Spec.** The tilemap spec's collision section.

**Built (review).** Moved from P4 to P3c after the second round of feedback from a 2D game
(2026-11-07), and changed to query the game's **moving bodies**, which is what the game asked
for: blockers are static props, while what a swing hits is players and NPCs, which a game keeps
itself. `query.rs`:
- **`Body { id, pos, radius }`**, a slice the game builds each tick.
- **`Sector::new(origin, facing, half_angle, radius)`** makes the arc's edges once with
  `euc_math::det`; `overlaps(center, r)` tests a circle against it with `+ − × ÷` and `sqrt`
  only (the wedge by a dot product, then the two edges, so a body whose circle crosses an edge
  counts). A half angle of π is a full circle.
- **`overlap_circle(bodies, center, radius, out)`** and **`overlap_arc(bodies, arc, out)`** push
  ids in slice order; **`CollisionWorld::overlap_arc_visible`** keeps only bodies the arc's
  origin has line of sight to.

Tests (`query_tests.rs`): `circle_overlap_counts_the_body_radius_in_slice_order`,
`arc_angle_and_radius_edges`, `arc_query_lists_ids_in_order_and_walls_block_the_visible_one`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C2 (sample, passed), with the change of scope to moving bodies accepted (delegated); record `reviews/done-sweep/TILE-09.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### TILE-10 Hitscan against moving bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | TILE-09 | done |

**Scope.** Bullets and pellets want "the first body this ray passes within r of, before the
first wall". Add a ray-versus-circles query over TILE-09's `Body` slice, stopped by
`CollisionWorld::raycast`. Tests: nearest body wins, walls and ray-blocking blockers stop it,
padding, ties, an origin inside a body.

**Spec.** The tilemap spec's collision section.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_tilemap`; `cargo run -p xtask -- ci`.

**Built (review).** `CollisionWorld::raycast_bodies(bodies, origin, dir, max_distance, pad,
skip) -> Option<BodyHit>` (`query.rs`): the world's raycast bounds the ray, then each body's
circle grown by `pad` is tested in slice order, the nearest entry winning and ties going to the
earlier body; `skip` leaves out the shooter. `BodyHit` carries the id, the slice index, the
distance and the entry point; an origin inside a body is a hit at 0.

Tests (`query_tests.rs`): `ray_hits_the_nearest_body_before_the_wall`,
`ray_ties_go_to_the_earlier_body_and_an_origin_inside_is_distance_zero`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/TILE-10.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### TILE-11 Draw-in and ragged edges for exploration masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | TILE-08 | done |

**Scope.** Newly seen ground should fill in over about a second, and the rim of what is seen
should wobble rather than be a clean circle. Give `ExploreMask` an optional draw-in: reveals
raise a target and `advance(dt)` moves shown values toward it at a rate; and an optional noise
term on the reveal falloff. Off by default, so existing masks behave as before. Tests: the fill
rate over fixed ticks, turning draw-in off, snapshots saving targets, a repeatable ragged rim.

**Spec.** The tilemap spec's exploration masks.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_tilemap`; `cargo run -p xtask -- ci`.

**Built (review).** In `explore.rs`:
- **Draw-in.** `set_draw_in(Some(rate))` keeps a target per value in each chunk; reveals raise
  targets and `value`, `changed_since` and uploads follow the shown values. `advance(dt)` raises
  shown values by `rate × dt` (fractions carried, so the fill speed does not depend on the tick)
  in chunks still settling. `target(cell)` reads what a cell is heading for; `set_draw_in(None)`
  shows every target at once. Snapshots save targets.
- **Ragged edge.** `set_edge_noise(Some(EdgeNoise { amplitude, scale, seed }))` moves each cell's
  distance from a reveal's centre by up to `amplitude` metres of `euc_math` value noise over
  world space, so the rim is ragged but fixed in the world.

Tests (`stream_tests.rs`): `draw_in_rises_toward_the_target_at_its_rate`,
`turning_draw_in_off_shows_every_target_and_snapshots_save_targets`,
`edge_noise_makes_a_ragged_but_repeatable_rim`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/TILE-11.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### TILE-12 Streaming helpers for endless 2D maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | TILE-08 | done |

**Scope.** A map with no edge generates regions round the player, adds their collision as they
arrive (`CollisionWorld::insert_chunk` already takes any key), and keeps the reveal field only
near the camera. Add a `StreamedGrid` that lists the regions to load within one radius and to
unload beyond a larger one, and let `ExploreMask` hand a chunk out and take it back, so a game
saves far chunks and reloads them. `ChunkCache` bakes per chunk already and needs no window.
Tests: load order, the hysteresis gap, unloads in key order, `forget`, bad layouts; a chunk out
and back keeps reveals made meanwhile.

**Spec.** The tilemap spec's collision and exploration sections; the iso spec's chunk cache.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_tilemap`; `cargo run -p xtask -- ci`.

**Built (review).**
- **`StreamedGrid`** (`stream.rs`): square regions of `region_size` metres, loaded while any part
  is within `load_radius` of the centre and unloaded once all of it is beyond `unload_radius`
  (at least the load radius, so a player on an edge does not thrash). `update(center, changes)`
  fills a `StreamChanges` with loads nearest first (ties in key order) and unloads in key order;
  `forget(key)` drops one without listing it; `region_at`, `region_bounds`, `distance`,
  `is_loaded`, `loaded`. The unload square is capped at `MAX_STREAM_SPAN` (1024) regions across.
  It returns lists rather than taking callbacks, so a game can borrow its world while acting on
  them.
- **`ExploreMask::take_chunk(key)`** returns a chunk's settled values and removes it;
  **`insert_chunk(key, values)`** puts them back, raising cells so reveals made while it was
  away are kept, and marks it changed.

Tests (`stream_tests.rs`): `chunks_leave_and_come_back_without_losing_reveals`,
`streamed_regions_load_nearest_first_and_unload_past_the_gap`,
`streamed_grid_rejects_bad_layouts`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/TILE-12.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### TILE-14 Blockers scoped to a chunk or a group

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TILE-07 | done |

**Goal.** A streamed world drops a region's props with the region, and a game removes or hides a
set of blockers (a door, a dressing pass) in one call. Blockers are global in `CollisionWorld`
today, so a prop a region laid out (some drawn past its edge for looks) keeps blocking after
the region is dropped, and the area that later shares those coordinates is blocked by it. Asked
for by a game with an endless streamed forest of 64 m blocks.

**Read first.** `euc_tilemap/src/collision.rs` (the blocker slots and the TILE-07 index); the
tilemap spec's collision section.

**Change.** `collision.rs`, `lib.rs`, a test file; the tilemap spec, `progress.md`,
`docs/what-to-use.md`.

**API.**

```rust
pub enum BlockerScope { Chunk((i32, i32)), Group(u32) }
impl CollisionWorld {
    pub fn add_blocker_in(&mut self, scope: BlockerScope, blocker: Blocker) -> BlockerId;
    pub fn add_convex_in(&mut self, scope: BlockerScope, blocker: ConvexBlocker) -> BlockerId;
    pub fn blocker_scope(&self, id: BlockerId) -> Option<BlockerScope>;
    pub fn scope_len(&self, scope: BlockerScope) -> usize;
    pub fn remove_scope(&mut self, scope: BlockerScope) -> usize;
    pub fn set_scope_enabled(&mut self, scope: BlockerScope, enabled: bool) -> bool;
    pub fn scope_enabled(&self, scope: BlockerScope) -> bool;
}
```

**Steps.** `remove_chunk(key)` also removes the blockers scoped `Chunk(key)`, whether or not
the chunk's cells are loaded. A masked scope's blockers leave the index but keep their ids and
shapes, so queries are unchanged in cost and order for the rest. Unscoped blockers and every
existing call work as before. Scope bookkeeping is in `BTreeMap`/`BTreeSet`, so it stays
deterministic.

**Tests.** `chunk_blockers_leave_with_their_chunk`, `removing_a_scope_removes_only_its_blockers`,
`a_masked_scope_blocks_nothing_until_unmasked`; the existing index-against-linear-scan tests.

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap`, clippy and fmt.

**Review.** No query allocates or changes order; a masked blocker is invisible to every query
(moves, rays, sight, path costs).

**Built.** As above. `CollisionWorld` also gains `cell_size()`, `chunk_cells()` and
`has_chunk(key)`. The mask is held on the scope, not the blockers: blockers added to a masked
scope start masked, and the mask outlasts `remove_scope` and `remove_chunk` until unmasked.
Tests in `scope_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 12: MARK; built in #1045 (`e7c870d2f`); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### TILE-15 Streamed regions over a collision world's chunks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TILE-12, TILE-14 | done |

**Goal.** A game lays out a block when the player nears it and drops it when far in a few lines:
the engine drives `StreamedGrid`, puts each near region's cells and scoped blockers into the
collision world through a callback, and removes far ones' cells and blockers before telling the
game, which drops what it drew there (ISO-41's `ChunkProps::remove_region`). Asked for by the
same game, which wrote this loop itself.

**Read first.** `stream.rs` (`StreamedGrid`, TILE-12); TILE-14.

**Change.** `stream.rs`, `lib.rs`, the TILE-14 test file; the tilemap spec, `progress.md`,
`docs/what-to-use.md`.

**API.**

```rust
pub struct StreamedRegions { /* a StreamedGrid and its last changes */ }
impl StreamedRegions {
    pub fn new(world: &CollisionWorld, load_radius: f32, unload_radius: f32) -> Result<Self, TilemapError>;
    pub fn grid(&self) -> &StreamedGrid;
    pub fn update(&mut self, world: &mut CollisionWorld, center: Vec2,
        load: impl FnMut(&mut RegionLoad<'_>), unload: impl FnMut((i32, i32))) -> &StreamChanges;
    pub fn unload_all(&mut self, world: &mut CollisionWorld, unload: impl FnMut((i32, i32)));
}
pub struct RegionLoad<'w> { /* the world, the key and its square */ }
impl RegionLoad<'_> {
    pub fn key(&self) -> (i32, i32);
    pub fn bounds(&self) -> (Vec2, Vec2);
    pub fn contains(&self, p: Vec2) -> bool;
    pub fn set_cells(&mut self, grid: CellGrid) -> Result<(), TilemapError>;
    pub fn add_blocker(&mut self, blocker: Blocker) -> BlockerId;
    pub fn add_convex(&mut self, blocker: ConvexBlocker) -> BlockerId;
    pub fn world(&self) -> &CollisionWorld;
}
```

**Steps.** One region is one collision chunk, so the world's chunks must be square. Unloads run
first (in key order), then loads (nearest first), as `StreamChanges` lists them. A region whose
`load` sets no cells reads as the world's `outside` value. It is bookkeeping and callbacks: what
a region holds stays the game's.

**Tests.** `streamed_regions_lay_out_and_drop_chunks_with_their_blockers`,
`streamed_regions_need_square_chunks`.

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap`, clippy and fmt.

**Review.** A dropped region leaves no chunk and no scoped blocker behind.

**Built.** As above. Tests in `scope_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 13: MARK; built in #1045 (`e7c870d2f`); its code-pin rows signed off (qa-lead, delegated); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### TILE-16 The tilemap tools read chunked maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TILE-05, TILE-04 | review |

**Scope.** Filed by `reviews/tile05-ruling.md` point 12. `tilemap_info` and `tilemap_read` (and
`tilemap_list` and `tilemap_validate`) read `.tilechunks` maps: info from the meta and tables,
reads from the chunks under the rectangle. Paint stays on `.tilemap.ron`.

**Spec.** Agent surface; TILE-05.

**Goal.** An agent lists, describes, reads and validates a streamed map as it does a whole one,
and a map larger than memory is never read whole to answer.

**Read first.** `reviews/tile05-ruling.md` points 3 and 12; the tilemap spec's Agent surface;
`euc_tilemap/src/agent_surface.rs` (TILE-04, and TILE-13's `read_map`), `src/chunked.rs`
(`prefix_len`, `decode`, `chunk_range`, `data_end`, `decode_chunk`).

**Change.** `euc_tilemap/src/agent_surface.rs` and `src/agent_surface_tests.rs`;
`src/chunked.rs` (`ChunkCells` reads its own cells, private to the crate) and `src/tile_stream.rs`
(uses those); `euc_engine_mcp_client/catalogue.json`, regenerated; the module spec,
`progress.md` and `docs/guide/big-maps.md`.

**API.** No Rust API but `agent_surface::CHUNKED_MAP_SUFFIX: &str = ".tilechunks"`. The five
tools keep their names, arguments and version 1; a `.tilechunks` path is new input, and the
results of a `.tilemap.ron` map do not change. For a `.tilechunks` map:
- `tilemap_list` adds `streamed_layers`, how many layers stream.
- `tilemap_info` adds `chunk_cells`, and on each streamed layer
  `streamed: {chunks: [across, down], stored_chunks, bytes}`. A streamed tile layer has no
  `filled_cells`: counting them would read every chunk.
- `tilemap_read` returns what the same rectangle of the whole map returns.
- `tilemap_validate` also checks every chunk's cells.
- `tilemap_paint` refuses it (`InvalidInput`).

**Steps.**
1. Split TILE-13's open (regular file, no link followed, no FIFO waited on, length from the
   handle) from `read_map`, and open both kinds of map with it.
2. Open a chunked map in the format's two reads: the header, then `prefix_len` bytes, refused
   before allocation when the file is shorter; then refuse a file that ends before `data_end`.
   The 64 MiB file limit stays for `.tilemap.ron` only: a chunked file is read in parts, each
   bounded by the format, and may be larger.
3. Read cells from the chunks under the rectangle, on the handle the tables came from.
4. Validate one chunk at a time, so memory does not grow with the map.

**Tests.** In `src/agent_surface_tests.rs`:
- `chunked_maps_are_listed_described_and_validated`: the list and info equal the whole map's but
  for the fields above, and the streamed bytes add up to the file's chunk data.
- `chunked_reads_equal_reads_of_the_whole_map`: seeded rectangles over every layer (streamed,
  flipped, small, parallax, value) of one map saved both ways.
- `a_chunked_read_reads_only_the_chunks_under_it`: a bad tile in one chunk fails only the reads
  over it and the validation.
- `a_chunked_map_is_not_painted`: refused, the file byte for byte as it was.
- `damaged_chunked_maps_are_refused_by_every_reading_tool`: empty, short, wrong magic, newer
  version, a meta length past the file, a missing last byte.
- `a_fifo_chunked_map_is_refused_without_blocking` (unix).

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo test -p euc_engine_mcp --test
contract`; `cargo test -p euc_engine_mcp_client`; `cargo run -p xtask -- ci`.

**Review.** No tool holds a chunked map whole; nothing is allocated from a length the file has
not backed; the checks and the reads are on one handle; `.tilemap.ron` results are unchanged.

**Built (review).** As above.

Provisional on: TILE-05 (`review`). TILE-04 is `done`.

Choices made here, and why:
- **`filled_cells` is left out of a streamed layer, not estimated.** The scope says info comes
  from the meta and tables, which know only which chunks hold cells; `stored_chunks` says that.
- **A chunked file has no size limit of its own.** Its parts are bounded: the meta (64 MiB), the
  tables (about 48 MiB), and the chunks under a read's 4,096 cells (under 4 MiB) or, validating,
  one chunk (at most 192 KiB) at a time.
- **Painting says what to do instead:** paint the `.tilemap.ron` source and cook it again.

Still open:
- The full `cargo run -p xtask -- ci` was not run by the implementer: the batch's merge thread
  runs it (`reviews/p5/parallel-batching-ruling.md`, Q1).

### TILE-17 Edits to streamed layers at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TILE-05 | review |

**Scope.** Filed by `reviews/tile05-ruling.md` point 12. `StreamedTileMap` is read-only. A game
edits a streamed layer's cells; a dirty chunk is pinned, or saved as a delta, and survives
eviction, and its edits read back when it streams in again.

**Spec.** What to build item 6; TILE-05.

**Goal.** A game changes cells of a streamed map while it runs. Drawing, reads and collision all
give the changed cell, it lasts however its chunk comes and goes, and it goes in the game's save.

**Read first.** `reviews/tile05-ruling.md` points 6, 7 and 12;
`reviews/p5/parallel-batching-ruling.md`; `euc_tilemap/src/tile_stream.rs` (`each_streamed`,
`stream_cell`, `region_cells`, `Charge`), `src/chunked.rs` (`decode_chunk`'s refusals),
`src/collision.rs` (`insert_chunk`, `value`), `src/stream.rs` (`StreamedRegions`) and
`src/explore.rs` (`ExploreSnapshot`, the model for a save).

**Change.** New `euc_tilemap/src/tile_edits.rs` and `src/tile_edits_tests.rs`;
`src/tile_stream.rs`, `src/chunked.rs` (`LayerRef` serialises), `src/collision.rs` (`set_cell`),
`src/lib.rs`, `src/tile_stream_tests.rs` (helpers shared, the walk takes edits); the module spec
and its settings, `progress.md`, `docs/guide/big-maps.md`, `docs/what-to-use.md` and the
`make-a-game` skill. The `MTCH` format, `euc_io` and the cook do not change.

**API.**

```rust
impl StreamedTileMap {
    pub fn set_tile(&mut self, layer: u16, col: i32, row: i32, tile: TileId, flip: u8)
        -> Result<(), TilemapError>;
    pub fn set_value(&mut self, layer: u16, col: i32, row: i32, value: u8)
        -> Result<(), TilemapError>;
    pub fn save_edits(&self) -> TileEdits;
    pub fn restore_edits(&mut self, edits: &TileEdits) -> Result<(), TilemapError>;
}
/// Serde. Layers in `LayerRef` order; cells row by row, as column, row, tile or value, flip.
pub struct TileEdits { pub layers: Vec<LayerEdits> }
pub struct LayerEdits { pub layer: LayerRef, pub width: u32, pub height: u32,
                        pub cells: Vec<(u32, u32, u16, u8)> }
pub const STREAM_EDITS_MB: &str = "tile.stream_edits_mb";
// TileStreamStats gains edited_cells, edit_bytes and edit_limit_bytes; TilemapError gains Edit.
impl CollisionWorld {
    pub fn set_cell(&mut self, cell: (i32, i32), value: u8) -> bool; // false: chunk not loaded
}
```

**Steps.**
1. Keep edits as a delta: a sparse map of edited cells per chunk, apart from the resident chunks
   and never written into them. Eviction, `ready` and `tile.stream_budget_mb` do not change.
2. Read the delta over the cooked cell in the draw and in the one cell read that `tile`, `value`,
   `value_cells` and `tile_cells` share. A chunk with no edits keeps its present loop.
3. Take an edit whether or not its chunk is resident. A cell whose chunk is not resident still
   draws nothing and reads `NotResident`, edited or not.
4. Refuse, changing nothing: a layer that does not stream, a cell off the layer, a tile past its
   set, a flip above 7, and a cell not edited before that would pass the limit. No refusal may
   depend on what is resident.
5. Count 16 bytes an edited cell and 128 a chunk with one. `tile.stream_edits_mb` bounds the sum;
   `charge_to` adds it to the resident bytes, brought up to date by `update`.
6. Save by layer cell, not by chunk, in one canonical order. Restore into a new store, checked as
   an edit is, and swap it in only when all of it passes.
7. `CollisionWorld::set_cell` for a region laid out before the edit, whose chunk the map may since
   have dropped.

**Tests.** In `src/tile_edits_tests.rs`:
- `edits_draw_read_and_collide_as_the_edited_whole_map`: seeded edits on every streamed layer,
  before and after the chunks are in, over empty chunks and layers cooked without flips, against
  the same edits made to the whole map.
- `edits_survive_eviction_and_read_back`: twice out and back, with an edit made while out.
- `saved_edits_restore_and_replace`: through RON into a map of another chunk size with edits of
  its own; the same cells edited in another order save the same; an empty save gives the cooked
  map.
- `bad_edits_and_saves_are_refused_and_change_nothing`.
- `edits_stop_at_their_memory_limit_whatever_is_resident`: a map with everything resident and one
  with nothing refuse the same edits.
- `edits_are_charged_to_the_residency`, `a_loaded_collision_chunk_takes_a_cell`.
- `an_edited_walk_is_the_same_whatever_the_load_timing`: TILE-05's walk with walls put up and
  taken down round it, at 0 delay and two seeded delay scripts, bit for bit equal to the walk over
  the edited whole map.

**Settings.** `tile.stream_edits_mb` (Int 1 to 1024, default 16, MB, Game, phase 5, live).

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo test -p euc_tilemap_cook -p
euc_gameplay_topdown -p euc_iso`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask --
ci`.

**Review.** No edit's result depends on residency; no edit is ever dropped but by a restore; the
draw of a map with no edits is the loop it was; a refused save leaves the map as it was.

**Built (review).** As above.

Provisional on: TILE-05 (`review`). The charge also builds on TILE-19 (`review`).

Choices made here, and why:
- **A delta, not a pinned chunk.** The scope allows either. A pinned chunk costs a whole chunk (2
  to 192 KiB) for one cell, cannot take an edit before it is read, and would still need a delta to
  save. The delta does all three alone.
- **An edit past the limit is refused, not dropped later.** Losing a player's change silently is
  worse than an error the game can answer. Lowering the limit drops nothing.
- **An edited cell in a chunk that is not resident reads `NotResident`.** So `ready` and
  `value_cells` keep one meaning, and the hold rule covers edits with nothing added.
- **The game writes a laid-out region's cell itself** (`set_cell`). The map does not know the
  collision world or, for a tile layer, what the game's flags mean there.
- **A save is refused when a layer's size changed.** Its cells would land in the wrong places. A
  re-cook that reorders layers of one size, or renumbers a set's tiles, is not detected.

Still open:
- Only streamed layers took edits, and no call set one cell back to the cooked map's; both are
  built in TILE-20 (review).
- `bench_streamed_draw_1080p` times a map with no edits; a view full of edited chunks has no bench.
- The full `cargo run -p xtask -- ci` was not run by the implementer: the batch's merge thread
  runs it (`reviews/p5/parallel-batching-ruling.md`, Q1).

### TILE-18 Maps beyond the import limits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TILE-05, TILE-03 | review |

**Scope.** Filed by `reviews/tile05-ruling.md` point 12. Tiled `.world` files and LDtk
multi-level worlds are assembled into one chunk file, with streamed layers allowed past
`MAX_LAYER_CELLS`. With it, an `eucalyptus-cook` subcommand that calls `MapCooker` (missing since
TILE-03). Rerun TILE-19's `chunk_layout_table` at the new sizes, and propose a Morton-ordered `MTCH`
version 2 only if reads arrive late.

**Spec.** What to build items 5 and 6; TILE-03; TILE-05.

**Ruling.** `reviews/p5/batch1-questions-ruling.md` point 4: row-major stays unless this WP's
rerun shows reads arriving late.

**Goal.** A world drawn as many maps in Tiled or LDtk cooks, from the command line, into one
`.tilechunks` file that streams as a single map, however large its layers are together.

**Read first.** The rulings above; `euc_tilemap/src/chunked.rs` (`write_chunked`, the reader's
refusals) and `src/asset.rs` (`validate`); `euc_tilemap_cook/src/{cook,tiled,ldtk}.rs`;
`euc_world_cook/src/bin/eucalyptus-cook-world.rs` (the pattern for a cook command);
`euc_tilemap/tests/chunk_layout_reads.rs`.

**Change.** New `euc_tilemap_cook/src/world.rs`, `src/bin/eucalyptus-cook-tilemap.rs`,
`tests/world.rs` and `tests/command.rs`; its `src/{cook,lib,tiled,ldtk}.rs`, `Cargo.toml`,
`tests/{cook,fuzz}.rs`; `euc_tilemap/src/{asset,chunked,lib,chunked_tests}.rs` and
`tests/chunk_layout_reads.rs`; the usage text of `eucalyptus-cook`; the module spec, `progress.md`,
`docs/guide/big-maps.md` and `docs/what-to-use.md`. The `MTCH` format stays version 1.

**API.**

```rust
// euc_tilemap
pub const MAX_STREAMED_LAYER_CELLS: u64 = 1 << 30;   // one streamed layer
pub const MAX_STREAMED_MAP_CELLS: u64 = 1 << 32;     // a map's streamed layers together
pub const WORLD_MAPS_LAYER: &str = "world_maps";     // the object layer listing a world's maps
pub const WORLD_MAP_KIND: &str = "world_map";
/// Writes a chunked map whose cells `fill` gives one chunk at a time.
pub fn write_chunked_from(meta: &TileMapAsset, streamed: &[(LayerRef, bool)], chunk_cells: u16,
                          fill: &mut dyn FnMut(ChunkFill<'_>) -> Result<(), TilemapError>)
    -> Result<Vec<u8>, TilemapError>;
// euc_tilemap_cook
pub fn assemble_world(path: &str, bytes: &[u8], world: Option<&str>,
                      files: &BTreeMap<String, Vec<u8>>, options: &ImportOptions,
                      chunks: &ChunkOptions) -> Result<AssembledWorld, ImportError>;
impl MapCooker<'_> {
    pub fn cook_world(&self, path: &str, world: Option<&str>, options: &ImportOptions,
                      chunks: &ChunkOptions, read: &dyn Fn(&str) -> Result<Vec<u8>, String>)
        -> Result<CookedMap, ImportError>;           // step euc.tilemap.world
}
```

```text
eucalyptus-cook tilemap import --map PATH [--level NAME] [--options FILE] [--out FILE] ...
eucalyptus-cook tilemap chunks --map PATH [--level NAME | --world NAME] [--options FILE]
    [--chunk-cells N] [--min-layer-cells N] [--out FILE] ...
```

**Steps.**
1. Let a streamed layer pass the import's 16 M cells, in the writer and the reader. Whatever holds
   a layer whole (`load_whole`, the import, a layer in the meta) keeps the old limits and refuses
   before it allocates.
2. Write from a callback that fills one chunk at a time, so no layer is ever in one piece.
   `write_chunked` uses it and writes the bytes it always wrote.
3. Place the maps: a `.world` file's `x` and `y`; an LDtk level's `worldX` and `worldY` (Free,
   GridVania) or the running sum of sizes (the linear layouts).
4. Join layers of the same name, tile set, order, offset within a cell, hidden flag and
   properties, keeping each map's own layer order. A map whose layers come in a conflicting order
   gets layers of its own.
5. Move and renumber objects across the world, references included, and list the maps on
   `world_maps`.
6. The cook step, keyed on every file the world reads, and the command over the project's cache.
7. Count reads and late frames at the new sizes in both chunk orders.

**Tests.** Every map, project and world in them is generated by the test.
- `euc_tilemap_cook` `tests/world.rs`: `a_world_draws_what_its_maps_draw` (seeded worlds, against
  the maps drawn one by one), `maps_with_the_same_layers_share_the_worlds`,
  `objects_and_maps_are_placed_and_renumbered`, `a_world_past_the_import_limit_streams`,
  `parallax_layers_stay_each_maps_own`, `an_endless_map_is_placed_by_its_own_origin`,
  `an_ldtk_world_joins_its_levels`, `ldtk_layouts_depths_and_worlds`,
  `bad_worlds_are_refused_with_a_reason`, `a_world_names_the_maps_it_needs`.
- `tests/command.rs`: `the_command_cooks_maps_and_worlds`,
  `bad_commands_fail_with_a_reason_and_write_nothing`. `tests/cook.rs`:
  `world_cook_is_cached_and_double_cooks`. `tests/fuzz.rs`: targets `tilemap_world` and
  `tilemap_ldtk_world`; what is written must open.
- `euc_tilemap` `src/chunked_tests.rs`: `cells_given_a_chunk_at_a_time_write_the_same_file`,
  `bad_chunk_cells_and_layers_are_refused`, `streamed_layers_have_their_own_size_limits`.
  `tests/chunk_layout_reads.rs`: `a_wide_worlds_reads_arrive_in_time_row_by_row` and the ignored
  `late_reads_table`.

**Settings.** None. The limits are the format's, not a game's.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo test -p euc_tilemap_cook -p
euc_gameplay_topdown -p euc_iso`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** `write_chunked`'s bytes did not change; nothing that holds a layer whole takes the
larger limits; no size from a world file is allocated before it is checked; two maps never write
the same cell without an error.

**Built (review).** As above. Chunks stay row by row, and no `MTCH` version 2 is proposed.

Provisional on: TILE-05 (`review`). The layout tables also build on TILE-19 (`review`).

**The layout count at the new sizes.** TILE-19's paths, view and settings, row-major / Morton.
TILE-19's own rows came out as before.

| Layer (cells) | Chunk | Bytes a cell | Reads, merge gap 256 KB (default) | MB spanned | Reads, no gap |
|---|---|---|---|---|---|
| 8192 × 8192 | 32 | 2 | 395 / 247 | 1.7 / 5.8 | 400 / 584 |
| 8192 × 8192 | 32 | 3 (flips) | 395 / 247 | 2.5 / 8.7 | 400 / 584 |
| 16384 × 4096 | 32 | 2 | 395 / 247 | 1.7 / 5.8 | 400 / 584 |
| 16384 × 16384 | 32 | 2 | 395 / 247 | 1.7 / 5.8 | 400 / 584 |
| 32768 × 2048 | 32 | 2 | 395 / 247 | 1.7 / 5.8 | 400 / 584 |
| 16384 × 16384 | 64 | 2 | 136 / 124 | 2.0 / 3.8 | 136 / 175 |

The counts stop growing once a row of chunks passes the merge gap: a wider world costs no more.

**Late frames.** Frames of 4,560 in which a chunk under the view had not arrived, row-major /
Morton, on `euc_io`'s simulated devices with the default gap and a 256 px load margin; the first 60
of each path's 1,200 are left out. On
`sata_ssd` and `network_devkit` it is 0 / 0 in every case. On `hdd`:

| Layers (cells) | Chunk | 12 px a frame | 24 px | 48 px | 96 px |
|---|---|---|---|---|---|
| 4 of 4096 × 4096 | 32 | 0 / 0 | 868 / 873 | 2068 / 3449 | 4550 / 4560 |
| 4 of 8192 × 8192 | 32 | 0 / 0 | 879 / 873 | 2735 / 3449 | 4560 / 4560 |
| 1 of 16384 × 16384 | 32 | 0 / 0 | 0 / 0 | 0 / 0 | 161 / 0 |
| 4 of 16384 × 4096 | 32 | 0 / 0 | 879 / 873 | 2735 / 3449 | 4550 / 4560 |
| 4 of 16384 × 4096 | 64 | 0 / 0 | 4 / 0 | 187 / 12 | 1057 / 949 |

At the table's camera speed (12 px a frame, 720 px a second) no read is late in either order. A
hard disk under a faster camera is late in both: with 32-cell chunks and four layers Morton is no
better at 24 px and worse at 48. Morton does better for one very wide layer at 96 px and for
64-cell chunks from 24 px. Larger chunks and a larger load margin help far more than the order,
so `docs/guide/big-maps.md` advises those. Both tables print with `cargo test --release -p
euc_tilemap --test chunk_layout_reads -- --ignored --nocapture`, the same on every machine.

Choices made here, and why:
- **"Reads arrive late" is judged at 12 px a frame,** the speed of TILE-19's table. Judged on a
  hard disk at faster cameras the answer is mixed, as the table shows.
- **The limits are 1 G cells a layer and 4 G a map.** A map still has at most 4 M chunk entries, so
  at 32-cell chunks that is four layers of 32,768 × 32,768; the error says to use larger chunks.
- **Two maps filling the same cell of the same layer is an error.** Letting one win would hide a
  misplaced map. Maps may overlap where their cells do not.
- **A parallax layer stays its own map's,** moved so it draws where its map alone would draw it.
  Joining them would slide them apart.
- **LDtk's `worldDepth`:** levels at other depths keep their own layers, lower depths first, with a
  `world_depth` property. The game decides which it draws.
- **Object ids change:** they are renumbered to be unique across the world. A reference to an
  object in a map outside the world becomes object 0, none.
- **An option file with a key the import does not know is refused** (`ImportOptions` denies
  unknown fields), since a misspelt mark would silently do nothing.
- **The command is a sibling binary,** as world partition's and lighting's are. Its dependencies
  sit behind the default feature `command`, so a game that only calls `MapCooker` can turn them
  off.

Still open:
- A `.world` file that places maps by file-name `patterns` is refused, with the reason; list the
  maps instead.
- Each source map keeps the import's limits (16 M cells a layer, 64 MiB a file), and the maps of
  one world hold at most 512 M cells together. The cook holds the imported maps and the finished
  file in memory.
- Parallax layers and layers under `min_layer_cells` stay resident, 16 M cells a map together.
- A sparse world pays 12 bytes of table for each empty chunk of the rectangle round it, always
  loaded.
- The full `cargo run -p xtask -- ci` was not run by the implementer: the batch's merge thread
  runs it (`reviews/p5/parallel-batching-ruling.md`, Q1).

### TILE-19 Streamed chunks in the IO residency and their layout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TILE-05 | review |

**Scope.** Filed by `reviews/tile05-ruling.md` point 12. Resident chunk bytes are charged to
`ResidencyManager` (`StreamCategory::World`), so the IO overlay and `io_residency` show them.
Chunks are laid out in Morton order if a measurement shows row-major costs reads.

**Spec.** TILE-05; the IO module's residency.

**Ruling.** `reviews/p5/parallel-batching-ruling.md`, Q2: one pinned entry per map, its id
passed by the caller; `StreamedTileMap` stays the only evictor; row-major order unless measured.

**Goal.** A streamed map's chunk memory shows in the IO overlay and `io_residency` beside the
other streamed assets, without the residency ever dropping a chunk; and the chunk order in the
file rests on a count of reads.

**Read first.** The rulings above and `reviews/tile05-ruling.md` points 3, 6 and 8;
`euc_io/src/residency.rs` (`admit`, `pin`, `set_floor`, `enforce`) and `src/sched.rs`
(`take_neighbours`, the merging of near ranges); `euc_tilemap/src/tile_stream.rs` (`update`) and
`src/chunk_io.rs`.

**Change.** `euc_tilemap/src/tile_stream.rs`, `src/tile_stream_tests.rs`, `Cargo.toml` (a direct
dependency on `euc_asset_db` for `AssetId`: L3 to L1, already under `euc_io`), new
`tests/chunk_layout_reads.rs`; the module spec, `progress.md`, `docs/guide/big-maps.md` and
`docs/what-to-use.md`. `euc_io` and the `MTCH` format do not change.

**API.**

```rust
impl StreamedTileMap {
    /// Counts this map's resident chunk bytes in `residency` (`Io::residency`) as one pinned
    /// asset `id` in `StreamCategory::World`, until the map drops or is charged elsewhere.
    pub fn charge_to(&mut self, residency: &Arc<ResidencyManager>, id: AssetId);
}
```

**Steps.**
1. The entry: `set_floor(id, 1)`, then `admit` at level 0, then `pin`. The floor holds before
   the entry exists, so no other thread's admit can evict it before the pin.
2. `update` admits the new byte count at its end when it changed, and takes no lock when it did
   not.
3. The entry and its floor go when the map drops, or when `charge_to` names another residency or
   id.
4. Count device reads for row-major and for Morton order over the same camera paths, through
   `euc_io`'s own merging. Keep row-major unless the count shows it costs reads.

**Tests.** In `src/tile_stream_tests.rs`:
- `resident_chunks_are_charged_to_the_residency`: after every update of a walk that loads and
  drops chunks, the `World` use is the map's resident bytes in one pinned entry;
  `ResidencyManager::residents` (what `io_residency` lists) and `IoOverlay` show it; dropping
  the map removes it.
- `the_residency_never_evicts_a_streamed_map`: past the budget, at budget 0 and under critical
  pressure the map keeps every chunk and streams as an uncharged one does, while another world
  asset is evicted; charging elsewhere or again leaves no old entry or floor.

In `tests/chunk_layout_reads.rs`: `row_major_costs_fewer_reads_than_morton`,
`a_row_wider_than_the_merge_gap_costs_more_reads_than_morton`, and the ignored
`chunk_layout_table`, which prints the table below.

**Settings.** None. `tile.stream_budget_mb` stays the map's own limit.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo run -p xtask --
check-server`; `cargo run -p xtask -- ci`.

**Review.** The residency can never evict the map's entry, between the admit and the pin
included; an update that changes nothing takes no lock; nothing is left behind when the map
drops.

**Built (review).** As above. Chunks stay row by row.

Provisional on: TILE-05 (`review`).

**The layout count.** Device reads after merging, row-major / Morton, summed over four paths of
1,200 frames (across, down, diagonal, wandering) at 12 px a frame: a 1920 × 1080 view of one tile
layer of 16 px tiles, load margin 256 px, unload 768 px, default settings. Each frame's requests
are queued together. Printed by `cargo test -p euc_tilemap --test chunk_layout_reads -- --ignored
--nocapture`; the same on every machine.

| Layer (cells) | Chunk | Bytes a cell | Reads, merge gap 256 KB (default) | MB spanned | Reads, no gap |
|---|---|---|---|---|---|
| 512 × 512 | 32 | 2 | 146 / 146 | 7.7 / 14.6 | 356 / 522 |
| 1024 × 1024 | 32 | 2 | 157 / 244 | 16.1 / 5.7 | 392 / 576 |
| 2048 × 2048 | 32 | 2 | 159 / 247 | 32.0 / 5.8 | 400 / 584 |
| 4096 × 4096 | 32 | 2 | 159 / 247 | 62.9 / 5.8 | 400 / 584 |
| 1024 × 8192 | 32 | 2 | 157 / 244 | 16.1 / 5.7 | 392 / 576 |
| 2048 × 2048 | 32 | 3 (flips) | 159 / 247 | 48.0 / 8.7 | 400 / 584 |
| 4096 × 4096 | 32 | 3 (flips) | **395 / 247** | 2.5 / 8.7 | 400 / 584 |
| 8192 × 1024 | 32 | 2 | **395 / 247** | 1.7 / 5.8 | 400 / 584 |
| 4096 × 4096 | 16 | 2 | 321 / 502 | 134.0 / 11.1 | 1389 / 2092 |
| 4096 × 4096 | 64 | 2 | **136 / 124** | 2.0 / 3.8 | 136 / 175 |

Choices made here, and why:
- **Row-major stays.** It costs fewer reads, or the same, in 17 of the 20 counts: about a third
  fewer at the default chunk size up to 4096 cells across. Its limit is a layer whose row of
  chunks (width × chunk size × bytes a cell) passes `io.coalesce_gap_kb`: over about 4,096 cells
  at 2 bytes, or 2,700 with flips. The rows under a view then no longer merge, and Morton would
  cost up to 1.6 times fewer reads. Morton for every map would cost most maps more, and Morton
  for wide layers only needs a new `MTCH` version, since version 1 refuses offsets out of table
  order.
- **Merged reads span more bytes** row by row, because `euc_io` reads the gaps too. The rule
  here is reads, not bytes; the column records it.
- **The caller's id is used as it is.** Two maps with one id would overwrite each other's entry;
  the doc says to give each map its own.

Still open:
- Question for a person: should layers whose row of chunks passes the merge gap be written in
  Morton order, in an `MTCH` version 2? The counts above are the case for it.
- The charge counts chunk cells only. The meta (small layers, objects, tables) is not in it.
- Under memory pressure a streamed map gives nothing back beyond its own budget, by the ruling.
- The full `cargo run -p xtask -- ci` was not run by the implementer: the batch's merge thread
  runs it (`reviews/p5/parallel-batching-ruling.md`, Q1).

### TILE-20 Edits to layers that do not stream

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | TILE-17 | review |

**Scope.** Filed by `reviews/p5/batch2-ruling.md` (point 5). `StreamedTileMap::set_tile` and `set_value` also
take a chunked map's resident layers, parallax layers included, under the same limit and in the same
save. Add a call that restores one cooked cell.

**Read first.** `reviews/p5/batch2-ruling.md` (point 5); TILE-17 above; `euc_tilemap/src/tile_edits.rs`
(`EditStore`), `src/tile_stream.rs` (`visible_sets`, `each_streamed`, `tile`, `value`, `region_cells`).

**Change.** `euc_tilemap`: `src/tile_edits.rs`, `src/tile_stream.rs`, `src/chunked.rs` (a cell's place
in its chunk, from the layer's width), `src/lib.rs` (docs), `src/tile_edits_tests.rs`. Docs: the module
spec, `progress.md`, `docs/guide/big-maps.md`, `docs/what-to-use.md`. The `MTCH` format and
`TileEdits` do not change.

**API.**

```rust
impl StreamedTileMap {
    // set_tile, set_value, save_edits, restore_edits: as they were, now for every layer.
    pub fn reset_cell(&mut self, layer: LayerRef, col: i32, row: i32)
        -> Result<bool, TilemapError>; // whether it was edited
}
```

**Steps.**
1. Take edits on every tile and value layer of the map into the same delta. A layer that does not stream is
   keyed by the chunks it would be cut into, so an edit costs the same 16 bytes a cell and 128 a chunk.
2. Read the delta over the meta's cells in the draw and in `tile`, `value`, `value_cells` and `tile_cells`.
   These cells are always there: they never read `NotResident`. A layer without an edit keeps its draw loop.
3. `reset_cell` forgets one edit, and the chunk's 128 bytes with its last; it refuses what an edit would
   for the layer and the cell, whatever is resident.
4. The save holds every edited layer in `LayerRef` order. Restore needs only that the layer exists
   at the same size, so a TILE-17 save restores, and so does one whose layer has since stopped or
   started streaming.

**Tests.** In `src/tile_edits_tests.rs`: `layers_that_do_not_stream_take_edits_as_the_whole_map_does`
(seeded over parallax, small and streamed tile and value layers, at three chunk sizes, before any read and
after, and through a save); `a_save_from_before_whole_layers_took_edits_still_restores` (TILE-17's text,
fixed, also into a map where nothing streams); `a_reset_cell_is_the_cooked_one_again`;
`every_layer_shares_the_edit_limit`. `bad_edits_and_saves_are_refused_and_change_nothing` said that
layers in the meta refuse edits; it now says they refuse the bad ones, and covers `reset_cell`.

**Settings.** None new. `tile.stream_edits_mb` bounds every layer's edits together.

**Done when.** `cargo test -p euc_tilemap --features tools`; `cargo test -p euc_tilemap_cook -p
euc_gameplay_topdown -p euc_iso`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Whether an edit is taken still never depends on what is resident; `min_layer_cells` changes neither what
a game may edit nor what an edit costs.

**Built (review).** As above. Provisional on: TILE-05 and TILE-17 (`review`). Choices made here:

- **The delta, not the meta's cells.** Writing into the layer itself would need the cooked cell kept
  to set it back, and would split the save and the limit in two. `StreamedTileMap::map` therefore still gives
  the cooked cells of these layers; `tile` and `value` give the edited ones.
- **`reset_cell` takes a `LayerRef`,** one call for both kinds, since it needs no value.
- **It does not write the collision world.** The cooked value may not be resident to write. The game reads
  `value` once it is, or lays the region out again.

**Measured** (release, on the cloud container beside other builds, so noisy): `bench_streamed_draw_1080p`,
a map with no edits, best of three medians 0.69 ms, and 0.68 ms before this WP.

**Still open.**
- Object layers and tile sets take no edits.
- `bench_streamed_draw_1080p` still times a map with no edits.
- The full `cargo run -p xtask -- ci` was not run by the implementer: it is run at the merge.

**Spec.** [tilemap.md](../../modules/world/tilemap.md); TILE-17.

## Module rules for implementers

1. The engine never names a game's tile meanings; flags are the game's.
2. Draw output is sorted and stable, so goldens do not churn.
3. No game's content enters the engine; tests generate their tile sets.
4. Collision queries are kinematic and run on the fixed tick: only + − × ÷ and `sqrt`, fixed
   iteration order, no allocation, and unknown values and missing chunks fail closed.
