# Saves batch: order, save format decisions, and GAME-61, GAME-63 and TERR-42 in full (2026-12-28)

Decision Maker (delegated by the project owner). Read at `032c25b2` on `saves-batch`; dependency statuses read
on `origin/main` at `22f786fa`. Nothing was built or run.

**Ruling: six items, in this order: GAME-61, GAME-63, TERR-42, TERR-03, GAME-60, GAME-66. The first three are
full WPs below and can start now. The save format changes once in each of two separate numbers: `SAVE_FORMAT`
3 (GAME-61) and `SAVE_SCHEMA` 5 (GAME-63). TERR-42 changes neither. The global part of a save stays JSON:
"reflect binary" is dropped from GAME-61. A game gets a schema number of its own.** No new crate, crate
edge, setting, shader or image golden.

## Findings that shape the ruling

- **One schema number for three items is not possible, and not needed.** GAME-61 changes the container
  (`SAVE_FORMAT`). GAME-63 adds fields to a pawn (`SAVE_SCHEMA`). A felled tree is a reflected component inside
  a cell's delta, whose bytes the save does not look into.
- **The cost in today's file is the byte lists.** `SubsystemBlob::data` and `CellDelta::data` are `Vec<u8>`
  written as JSON number arrays: up to four characters a byte, and one `serde_json::Value` a byte on load.
  The pawns are small beside a streamed world's cells.
- **Reflect binary would cost more than it gives.** None of `PawnSave`, `WorldTransform`, `CharacterMovement`,
  `RespawnPoint` or `GuidMinterState` derives `Reflect`. `Value` has no `u64`. Every `Migration` works on
  `serde_json::Value`, so older files would need the JSON path for good beside a second one.
- **A game's own schema number collides with the engine's.** `engine_migrations` tells a game to put its steps
  after the engine's, which makes its number `SAVE_SCHEMA + 1`. When the engine rises to 5, that game's old
  files are read as engine schema 5 and its step never runs. This is free to fix before a game ships.
- **A stable key alone does not keep a tree felled.** `FoliageScatter::offer` mixes `type_index` into the
  lattice's hash (`rule.seed ^ (type_index << 48)`), and `GroundCoverRules` does the same. A renumbered type
  grows at other places, so its x and z bits change too. TERR-42's first option as written fails its own gate.
- **`type_index` is in more than saves.** The `.mted` edit log stores it, and so do the `MTFL` payload and the
  removal event. Keeping the number fixed mends all of them; a new key in saves mends one.
- **An `Inventory` is lost with its cell.** `Inventory` is not reflected, so a cell's delta leaves it out, and
  `capture_save_with` leaves out the entities live cells own. GAME-63 as filed covers pawns no cell owns.
- **Streamed terrain has no collider.** Neither `euc_terrain` nor `euc_world_physics` makes one. PHYS-06b
  proved the shape's path with a test, and PHYS-06c streams the cook's listed colliders only.
- **Weather has no snapshot code, and replication has no replicated-resource slot**, which its spec relies on.

## Decisions

These are save format and persistence choices under "Human review required" in the gameplay and terrain specs.
Precedent: `reviews/p5/game16-ruling.md` point 2. AGENTS.md keeps nothing here for a person: marking a WP
`done`, marking an Open section Decided, crate audits and the protected paths stay a person's, and no item
below needs one of them to be built. **Person check "Save format and migration changes" for GAME-61, GAME-63
and TERR-42: met by this delegated ruling. It is the Decision Maker's, not Ollie's.**

- **D1. `SAVE_FORMAT` 3: a JSON head, then raw bytes.** The payload is the head's length, the head (header,
  global, and a list of sections with their lengths) and the sections' bytes end to end. It keeps GAME-16's
  64 KiB zstd frames over the whole payload. A frame per section is refused: most cell deltas are a few
  hundred bytes, which compress badly alone, and whole chunks are what GAME-60 gives to jobs.
- **D2. The global part stays JSON.** Reasons above. The spec's `.msav` line changes from "global (reflect
  binary)" to what is built. If a profile ever shows the head's parse to matter, that is a new format then.
- **D3. Migrations never see section bytes.** A migration gets each subsystem as `{key, version, section}` and
  each cell as `{cell, section}`, `section` being an index the codec made. It may drop or reorder entries. The
  bytes have versions of their own (`SubsystemBlob::version`, `CELL_DELTA_VERSION`), and their owners migrate
  them. Files of formats 1 and 2 are brought to the same view first, so a migration has one shape to handle.
- **D4. The engine and the game each have a schema number.** The file gains `game_schema: u32`. The engine's
  steps run first, then the game's. Formats 1 and 2 have game schema 0.
- **D5. Items are saved by string id and slot index, never `ItemId`** (GAME-17's ruling, kept). What a load
  cannot place is kept on the entity, written into the next save and reported. Nothing is dropped.
- **D6. The live game decides the bag.** A load uses the live `Inventory`'s layout, not the saved one, so a
  patch can change a bag. The saved layout name is there for a game that has to spawn the entity.
- **D7. An inventory after a load is one a transaction could have made**: slot kinds, stack limits and weight
  hold. What no longer fits goes with D5's kept items. Over-weight is not allowed as an exception: `apply_txn`
  refuses every op that leaves a bag over its weight, so such a player could not even drop a single item.
- **D8. A foliage type's index is its stable id.** The author writes it (`id`), and a table whose ids are not
  0, 1, 2 and so on is refused by everything that scatters. A type taken out keeps its entry with no rule or
  placement. The key, the event, `MTFL`, `.mted` and the scatter's seeds stay byte for byte as they are.
- **D9. The corpus lists the pairs that were written**, not a formula. Today's `required()` would ask for
  schema 5 in formats 1 and 2, which no build ever wrote.

## The batch

| # | WP | Why here | Provisional on |
|---|---|---|---|
| 1 | GAME-61 (M) | The container and the game's number come first, so GAME-63 is written once | GAME-16 |
| 2 | GAME-63 (M) | A game with items cannot save them today | GAME-16, GAME-17, GAME-61 |
| 3 | TERR-42 (S) | Free before a game ships a streamed world, a save migration after | none |
| 4 | TERR-03 (S) | Nothing stands on streamed terrain without it: the most useful world item here | none |
| 5 | GAME-60 (M) | An autosave encodes, compresses and syncs a file inside a tick; needs format 3 | GAME-16, GAME-61 |
| 6 | GAME-66 (M) | Aimed abilities; one new task over `SceneQuery`, which `euc_gameplay` already uses | GAME-18 |

Items 1 to 3 are one PR or three, as you like. If 1 and 2 share a PR, each still adds its own corpus file from
the commit that made it. Ask for 4, 5 and 6 to be expanded one at a time.

**Provisional dependencies.** The rule in `build/README.md`, step 1, holds here: an item may start when each
dependency is `done`, or merged to main at `review` and not reopened. GAME-16, GAME-17, GAME-18, GAME-77 and
NARR-09 are at `review` on main, so they count. Each PR lists them, Built says `Provisional on:`, and the WP
is marked `done` only after they are. **What is only in PR 1205 does not count until it merges.** GAME-61
inside this branch is a stacked dependency: GAME-63 and GAME-60 may be built on it and merge after it or with
it. TERR-42 and TERR-03 have only `done` dependencies.

**Fixed now for the later three**, so that 1 to 3 do not have to change:

- TERR-03: the `Terrain` tile and the collider must split each quad along the same diagonal. Use PHYS-06b's
  one-part batch, prepared in staging. No edit to `engine/layers.ron` (protected): `euc_terrain` is at L3 and
  `euc_physics` at L2. Settle when expanding whether a feature keeps physics out of a build without it, and
  whether per-quad materials are in.
- GAME-60: capture stays on the tick at the end of `gameplay.saves`; encoding, compressing and writing go to
  jobs. Saves to one slot finish in the order asked. A load of a slot, and a mission retry, wait for that
  slot's save (GAME-49 must keep passing). `save_now` stays synchronous. With no workers, as in a browser, it
  runs inline. An outcome's tick may vary, so nothing in the simulation may read it.
- GAME-66: the task sits in the linear task list, and its miss behaviour is data.

**Not in this batch.**

| Item | Ruling |
|---|---|
| WTHR-06 | Dependencies are `done`; not built. Larger than S: replication has no resource slot. Next batch. |
| GAME-64 | Can start (provisional on GAME-17). After GAME-63 and GAME-60, whose calls `save` and `give_item` use. |
| GAME-79 | Can start (provisional on GAME-77). It is a design question first: expand before starting. |
| NARR-10 | Can start (provisional on NARR-09). After the saves group, since its threads must be saved. |
| NARR-20 | Not now: its gate is a golden that a person approves. |
| TERR-38 | Dependencies are `done`; not built. After GAME-60: it stores more in cell deltas. |
| POP-02 | Dependencies are `done`, but L, and its benches need the population budget table changed. Split first. |
| LGT-67, LGT-68 | Cannot start until PR 1205 merges (WPART-46, LGT-66). Both are outlines: expand first. |
| CHAR-50, CHAR-52 | Cannot start until PR 1205 merges (CHAR-44, CHAR-51), and they are P6. |

**Already covered: none.** TERR-03 is not covered by PHYS-06b or PHYS-06c (above), so nothing closes early.

---

## Replacement text: GAME-61

### GAME-61 Raw sections in saves, and a game's own schema

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16 | todo |

**Goal.** A save stores its subsystem blobs and cell deltas as bytes, not as JSON number lists, and a game's
save migrations have a number the engine never uses. Every older file still loads.

**Read first.** `reviews/saves-batch-ruling.md` D1 to D4 and D9; `reviews/p5/game16-ruling.md`; module spec
Data formats (`.msav`), "Save/load in a streamed world"; `save.rs` (`SaveCodec`, `Migration`,
`engine_migrations`); `tests/save_format.rs`; `tests/fuzz.rs`; `tests/framework.rs`
(`older_schemas_are_migrated`).

**Change.** `euc_gameplay/src/save.rs`; `tests/save_format.rs`, `tests/save_corpus/`, `tests/fuzz.rs`,
`tests/framework.rs`; the module spec's `.msav` line, Implementation status and "Still to do"; `progress.md`.

**Format 3.** The 18-byte header and the closing blake3 are as now. All numbers are little-endian.

```text
stored  = game_schema u32 | decoded length u64 | frame lengths u32 each | zstd frames of 64 KiB chunks
payload = head length u64 | head (JSON) | each subsystem's bytes, in order | each cell's bytes, in order
head    = { header, global, subsystems: [{ key, version, bytes }], cells: [{ cell, bytes }] }
```

**API.**

```rust
pub const SAVE_FORMAT: u16 = 3;

impl SaveCodec {
    /// The engine's schema and steps, with game schema 0.
    pub fn new(schema: u32, migrations: Vec<Migration>) -> Self;             // as now
    /// The game's own schema and steps, which run after the engine's.
    pub fn with_game(self, schema: u32, migrations: Vec<Migration>) -> Self;
    pub fn game_schema(&self) -> u32;
    /// Takes a whole save as JSON, `data` as number lists, and writes it in the current format.
    pub fn encode_payload(&self, schema: u32, payload: &[u8]) -> Result<Vec<u8>, SaveError>; // as now
}

pub enum SaveError {
    // added
    NewerGameSchema { found: u32, supported: u32 },
    MissingGameMigration(u32),
    GameMigration { from: u32, message: String },
}
```

`SaveGame`, `SubsystemBlob`, `CellDelta` and `Migration` do not change. The head's types are private.

**Steps.**
1. Give the format-2 frame reader the bytes after `game_schema`, so formats 2 and 3 share it. Order of checks:
   magic, format, lengths, hash, engine schema, game schema, then decompress.
2. Encode: build the head from borrowed data, then append each section's bytes. `MAX_SAVE_PAYLOAD` is checked
   on the whole payload before compressing.
3. Decode: check the head's length, then that 8, the head and the stated section lengths add up to exactly the
   payload, with checked adds. Anything else is `Corrupt`. Allocate nothing from a stated length before this.
4. Bring every format to D3's view. For format 3 replace each `bytes` with `section`. For formats 1 and 2 take
   each `data` list out into a section first; one that is not a list of whole numbers from 0 to 255 is
   `Corrupt`.
5. Run the engine's steps, then the game's. Then put the sections back: a `section` that is out of range, or
   used twice, is `Corrupt`. A section no entry names is left out.
6. Keep the check that what was read can be written back, on the head only.
7. `encode_payload` uses step 4's code for `data` lists. A payload with no such lists is written as it is, so
   tests can still make a well-framed file with a bad payload.
8. Replace `required()` with a list, `CORPUS: [(schema, format)]`: (1, 1), (2, 1), (3, 1), (4, 1), (4, 2),
   (4, 3). The guard asserts that the last pair is `(SAVE_SCHEMA, SAVE_FORMAT)`. Bless (4, 3). Do not write
   any older file again.
9. Docs: `engine_migrations`, `SaveCodec` and `Migration` say that a game uses `with_game`, that its steps see
   the engine's current shape, and that they never see section bytes.

**Tests.**
- `format_3_stores_sections_as_raw_bytes`: for blobs of 0, 1,000, 40,000 and 100,000 bytes and two cells, the
  decoded length is exactly 8 + head + the sections' lengths, the sections' bytes are found at their places,
  the file reads back equal, and encoding twice gives the same bytes.
- `the_section_view_is_the_same_from_every_format`: one step that records what it sees is run on the same
  save in formats 1, 2 (the corpus file) and 3. The three views are equal and hold no `data`.
- `a_migration_may_drop_or_reorder_sections`: the right bytes stay with the right keys. A step that repeats an
  index, or names one past the end, is `Corrupt`.
- `a_games_schema_is_its_own`: a game at 1 writes a file; a codec with the engine's schema raised by one and
  the game's at 2 runs the engine's step and then the game's, once each, in that order. Control, the
  way it is done today: a file written with `new(SAVE_SCHEMA + 1, ..)` and read with that number raised by one
  and both steps listed never runs the engine's step.
- `a_newer_game_schema_is_refused` before anything is decompressed, and a missing game step is named.
- `a_damaged_head_is_refused`: a head length past the payload, section lengths one too many and one too few,
  and lengths that overflow a `u64` when added.
- The existing damaged-table, hash-first, newer-format and `format_1_still_loads` tests, at format 3. Every
  corpus file loads to its unchanged `.expected.json`.
- Fuzz: `gameplay_save` seeds gain a format-2 file (from the corpus) and keep one format-3 file of several
  frames. Format 3 holds the payload and the sections copied from it, so `per_byte` becomes 12,288 (twice
  about 5,100, rounded up); the comment gives that sum. If a run goes past it, find
  the allocation before raising the bound.

**Goldens.** One new corpus file with its expected JSON. No existing one changes.

**Done when.** The tests pass in `euc_gameplay` with and without `world` and in `euc_narrative`; a fuzz run of
the `gameplay_save` target is clean; `cargo run -p xtask -- ci --affected --test-jobs 4` passes; the spec and
`progress.md` are updated.

**Review.** Code review. Save format: met by `reviews/saves-batch-ruling.md`.

**Not in scope.** Reflect binary (D2). A thumbnail. Reading only the header for a save menu. Jobs (GAME-60).
`write_atomic` in platform.

**Spec.** Gameplay-framework Data formats and schemas (`.msav`).

---

## Replacement text: GAME-63

### GAME-63 Inventories in saves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16, GAME-17, GAME-61 | todo |

**Goal.** A pawn's `Inventory` and `Carried` come back from a save, slot for slot. After a patch that changes
items or bags, what no longer fits is kept and reported, never lost.

**Read first.** `reviews/saves-batch-ruling.md` D5 to D7 and D9; `reviews/p5/game17-ruling.md` 2;
`inventory.rs` (`Inventory`, `accepts`, `add`, `ItemCatalog`); `interaction.rs` (`Carried`); `save.rs`
(`PawnSave`, `capture_save_with`, `restore_save_with`, `Restored`); `tests/save_roundtrip.rs`.

**Change.** `euc_gameplay/src/save.rs`, `src/inventory.rs`, `src/lib.rs` (exports);
`tests/save_items.rs` (new), `tests/save_roundtrip.rs`, `tests/save_format.rs`, `tests/save_corpus/`;
`docs/guide/items.md`; the module spec's Implementation status and "Still to do"; `progress.md`.

**API.**

```rust
pub const SAVE_SCHEMA: u32 = 5;
/// Schema 4 to 5: the payload is unchanged; a pawn may now hold items.
pub const MIGRATE_ADD_ITEMS: Migration;

pub struct PawnSave {
    // added, each `serde(default, skip_serializing_if = "Option::is_none")`
    pub items: Option<ItemsSave>,
    /// `Carried::items`. Its limits are the game's and are not saved.
    pub carried: Option<BTreeMap<String, u32>>,
}

pub struct ItemsSave {
    /// `InventoryLayout::name` when it was saved.
    pub layout: String,
    /// Filled slots only, ascending.
    pub slots: Vec<SlotSave>,
    /// Items an earlier load could not place. Left out when empty.
    pub unplaced: Vec<ItemCount>,
}
pub struct SlotSave { pub slot: u16, pub item: String, pub count: u32 }
pub struct ItemCount { pub item: String, pub count: u32 }

/// What a load could not put in an entity's `Inventory`. It goes into the next save.
pub enum SavedItems {
    /// The entity had no `Inventory`, or the world no `ItemCatalog`.
    Waiting(ItemsSave),
    /// The rest was placed.
    Left(Vec<ItemCount>),
}
impl Component for SavedItems {}

/// Tries again: call it after giving a spawned entity its `Inventory`, or once there is room.
/// Returns how many items are still not placed.
pub fn place_saved_items(world: &mut World, entity: Entity) -> Result<u64, InventoryError>;

pub struct Restored { /* added */ pub items_left: usize }       // entities with a `SavedItems` after the load
```

**Steps.**
1. Capture. With an `Inventory`: its filled slots by the catalog's string ids, and `Left`'s items as
   `unplaced`. With none and a `Waiting`: that record, unchanged. With neither: `None`. A filled slot whose
   item the catalog cannot name, or no catalog, fails the save with `SaveError::Items(String)`: a save that
   quietly leaves items out is worse than one that reports.
2. Restore. An entity whose save has `items: None` keeps its inventory and any `SavedItems`, as an older save
   must; `carried: None` keeps `Carried`. Otherwise the live `SavedItems` is removed first.
3. With a live `Inventory` and a catalog, start from an empty one over the **live** layout, so a starting kit
   does not add to the saved items:
   - first pass, by slot: an item goes in its saved slot when the slot exists, is empty and accepts it, up to
     `max_stack` and the weight limit;
   - second pass: what is left, then `unplaced`, goes through `add`, in order;
   - the remainder is `Left`. An id the catalog does not know goes there at once.
4. With no `Inventory` or no catalog the whole record is `Waiting`. `place_saved_items` runs step 3 for a
   `Waiting`; for a `Left` it only adds to the live inventory. It removes the component when nothing is left.
5. `Carried`: the counts replace the live ones and the live limits stay. A count over its limit is kept. An
   entity without one gets a `Carried` with no limits.
6. A load sends no `ItemEquipped`: the docs say that a game sets its equipment effects from the slots after a
   load. One warning per load gives the number of entities and the first few item ids not placed.
7. `CORPUS` gains (5, 3), blessed by this build: slots, `unplaced` and `carried` all filled.
8. `items.md`: a short "Saving items" part (what is saved, `place_saved_items`, showing `SavedItems` to the
   player, renaming an item with a `with_game` step), and inventories leave its "Not built yet".

**Tests** (`tests/save_items.rs` unless said).
- `an_inventory_comes_back_slot_for_slot`: gaps, part stacks and an equipment slot, into a live entity that
  has a starting kit. The inventories are equal and there is no `SavedItems`.
- `items_are_saved_by_name`: a catalog with an item added that sorts first, so every `ItemId` moves. The same
  items come back. Control: assert that the `ItemId`s did move.
- `nothing_is_lost_when_the_game_changed`: 500 seeded cases of a changed catalog (items gone, smaller
  `max_stack`, heavier, other `equip`) and layout (fewer slots, other kinds, other limit). For every id the
  inventory plus `SavedItems` equals what was saved; every slot kind, stack limit and weight limit holds; and
  over the cases each cause leaves something at least once. Saving and loading again under the first catalog
  and layout, with nothing done between, gives the same total for every id.
- `a_spawned_entity_keeps_its_items_waiting`: a load into an empty world, saved again: the same `items`. Then
  an `Inventory` and `place_saved_items`: all placed, component gone.
- `placing_the_rest_adds_and_does_not_replace`: a `Left` with items picked up since.
- `an_empty_saved_bag_empties_the_live_one`, and `an_older_save_leaves_the_live_bag_alone` (schema 4 file).
- `carried_comes_back_and_keeps_live_limits`, with a count over its limit.
- `a_bag_the_catalog_cannot_name_fails_the_save`.
- Damaged records do not panic and make no items: a slot listed twice, a count of 0, counts that add past
  `u32::MAX`, a slot past the layout.
- `save_roundtrip.rs`: random inventories and `Carried` join the worlds. The fuzz seeds gain a pawn with items.

**Goldens.** One new corpus file with its expected JSON. No existing one changes: the new fields are left out
when empty.

**Done when.** The tests pass with and without `world`; `cargo run -p xtask -- ci --affected --test-jobs 4`
passes; the guide, spec and `progress.md` are updated.

**Review.** Code review. Save format: met by `reviews/saves-batch-ruling.md`.

**Not in scope.** Inventories of entities a streamed cell owns, and dropped pickups (GAME-82). Networked
inventories (GAME-62). Attributes, effects and active abilities in saves.

**Spec.** Gameplay-framework Save/load in a streamed world.

---

## Replacement text: TERR-42

### TERR-42 Foliage types keep their number

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TERR-10 | todo |

**Goal.** Adding, moving or taking out a foliage type cannot bring felled trees back. A type's place in the
table is an id its author writes, and a table whose ids and places differ is refused.

**Read first.** `reviews/saves-batch-ruling.md` D8 and its findings; `euc_terrain/src/foliage_type.rs`,
`foliage_removal.rs` (the module docs); `ground_cover.rs` (`GroundCoverRules::new`);
`euc_terrain_cook/src/foliage.rs` (`FoliageScatter::new`, `offer`), `terrain_command.rs` (`TypeFile`),
`cache.rs` (`encode_rules`); `euc_procgen_bake/src/terrain.rs` (`foliage_types`).

**Change.** The files above and `euc_terrain_cook/src/edit.rs` where it takes a table; every
`FoliageType::new` call (mechanical); `euc_terrain_cook/tests/foliage_removal.rs`, `tests/command.rs`;
`docs/guide/big-maps.md`; the terrain spec's Implementation status; `progress.md`.

**API.**

```rust
pub struct FoliageType {
    /// The type's number for the life of the world: its place in the table, which instances, edits
    /// and saves name it by. Never give a used number to another type.
    pub id: u16,
    // the rest as now
}
impl FoliageType {
    pub fn new(id: u16, name: &str, tier: FoliageTier, min_spacing_m: f32) -> FoliageType;
}

/// Sorts types written in any order into a table. Refuses two types with one id, and a gap.
pub fn foliage_table(types: Vec<FoliageType>) -> Result<Vec<FoliageType>, TerrainError>;
/// Whether every type is at the place its id says.
pub fn check_foliage_table(types: &[FoliageType]) -> Result<(), TerrainError>;
```

**Steps.**
1. Add `id` and the two functions. The gap's message says what to do: "a type taken out of the world keeps its
   entry, with no rule and no placement".
2. `FoliageScatter::new`, `GroundCoverRules::new` and the procgen bake call `check_foliage_table`. They never
   sort: a caller whose rules name places must see the error.
3. In the terrain file each type's `id` is required, with no default. A default of "its place" would let an
   inserted type renumber the rest, which is the fault. The command builds its table with `foliage_table`, so
   the file's order does not matter; rules and canopies go on naming types by name.
4. Leave `encode_rules`, `MTFL`, `.mted`, `FoliageKey`, `FoliageRemoved` and the hashes alone. In a table that
   passed the check, the id is the place, so no cook key or cooked byte changes.
5. Replace the "append-only" notes in `foliage_type.rs`, `foliage_removal.rs` and `big-maps.md` with the rule:
   give a new type the next number, in any order; keep the entry of a type taken out; never use a number again.
   The guide says plainly that the engine cannot see a number given to another type.

**Tests.**
- `a_type_added_before_a_felled_trees_type_leaves_it_felled` (`foliage_removal.rs`, over cooked ground and
  `cook_cell`, not a list by hand): cook types oak (0) and pine (1), fell every pine in a cell, and save its
  delta. Cook again from a table written as birch (2), oak (0), pine (1), birch having a rule of its own. Load
  the delta. At least 10 felled pines are in the new list, every one of them is removed, and no other instance
  is. **Control:** the same with the ids given by the written order (birch 0, oak 1, pine 2) and the rules to
  match: no felled pine stays felled. This shows that the test sees the fault.
- `a_table_out_of_place_is_refused` by the scatter, the ground-cover rules and the procgen bake.
- `foliage_table_sorts_and_refuses_repeats_and_gaps`, an empty table and 65,536 types included.
- `command.rs`: types written in another order give the same mask bytes; a missing `id`, a repeated one and a
  gap are errors that name the type.

**Goldens.** None changes. If a cooked golden or a cache key changes, an id was given wrongly in the change:
stop and find it.

**Done when.** The tests pass in `euc_terrain`, `euc_terrain_cook`, `euc_terrain_render` and
`euc_procgen_bake`; `cargo run -p xtask -- ci --affected --test-jobs 4` passes; the docs are updated.

**Review.** Code review. Save key: met by `reviews/saves-batch-ruling.md`. The key itself does not change.

**Not in scope.** A record of shipped tables that would catch a reused number. Types by name in the
`terrain_*` agent tools, which go on taking the number.

**Still open.** Another type near a tree can crowd it out or make room for it when the world is cooked again.
A felled tree that is not in the new list has nothing to remove, and a tree that was never there before stands.

**Spec.** Terrain-foliage persistent foliage and removals; Human review required.

---

## Changes elsewhere

- `docs/game-engine/build/gameplay/gameplay-framework.md`: the two texts above. File:

  > ### GAME-82 Items of streamed entities, and dropped items, in saves
  >
  > | Milestone | Size | Depends on | Status |
  > |---|---|---|---|
  > | P5 | M | GAME-63, GAME-45 | todo |
  >
  > **Scope.** Outline, filed by `reviews/saves-batch-ruling.md`; expand before starting. An entity that a
  > streamed cell owns loses its `Inventory` when the cell unloads: the component is not reflected, so the
  > cell's delta leaves it out. A chest a player filled comes back as authored. An item dropped by
  > `InventoryOp::Drop` is not `Persistent`, so a load loses it. To settle when expanding: a reflected form by
  > string id that a cell's delta can hold, though `ItemId` needs the catalog to be named; which cell takes a
  > dropped item; and when dropped items are cleared away.
  >
  > **Spec.** Gameplay-framework Save/load in a streamed world.

- GAME-60: its dependencies become `GAME-16, GAME-61`, and its Scope gains this ruling's "Fixed now" lines.
- `docs/game-engine/build/world/terrain-foliage.md`: TERR-42's text above.
- Gameplay spec, Data formats: the `.msav` line gives format 3 as built, with `game_schema`, and keeps the
  thumbnail as not built. "Versioning uses `euc_reflect` migrations per component" gains: pawns and the header
  use `Migration` on JSON; cells and subsystems have versions of their own.
- This file goes to `reviews/saves-batch-ruling.md`. If you use another path, change the names above.

## Must not

- Change `SAVE_SCHEMA` in GAME-61, or `SAVE_FORMAT` in GAME-63.
- Write any existing corpus file again, or accept a changed `.expected.json`.
- Save an `ItemId`, or drop an item without a `SavedItems` that holds it.
- Give a missing foliage `id` a default, or sort a table inside the scatter.
- Edit `engine/layers.ron`, `verify/` or `goldens/` for the first three items: none needs it.
- Record any of this as Ollie's decision, or mark a WP `done`.
