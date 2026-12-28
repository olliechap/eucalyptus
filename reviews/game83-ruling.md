# GAME-83 ruling: a save's cost does not grow with the world's history (2026-12-28)

Decision Maker (delegated by the project owner). Read: `25b1f9d6` on `saves-batch`, after GAME-60 and GAME-66.
Nothing was built or run. Expands the GAME-83 outline of `reviews/game60-ruling.md`.

**Ruling: GAME-83 is one WP, size M. The tick only reads: a pointer for each stored cell, and the values of the live
entities. Comparing, encoding and sorting out the tombstones move to where the save is written. A stored cell is
encoded once, by the first save after it unloads, and keeps those bytes. Live cells are not sliced. Compressing
the stored deltas in memory is not in this WP.** No `engine/layers.ron` edit, new crate, third-party crate, setting,
save format change or golden.

## Findings that shape the ruling

- **The time goes to work that needs no world.** For a stored cell, `capture_deltas` clones the `CellDelta`, and
  `save_partition_cells` then builds its value form and encodes it. About 83 of the 85 ms are this, for deltas that
  have not changed since the last save.
- **A stored delta changes only when its cell activates.** `CellPersist::begin` takes it out of the store, `finish`
  puts a new one in, and `load_deltas` replaces them all. Between those it can be shared.
- **For a live cell, only the read needs the world.** `TrackedSet::capture` reads each component with `get_value`,
  then turns it to bytes, compares, decodes the baseline and makes a patch. `is_alive` and `get_value` are the only
  calls to the world.
- **The same function serves an unload.** `before_write`, `retire`, `finish` and `snapshot` all call it. Two copies of
  its rules would drift apart, and saves with them.
- **The tombstones need every delta.** The global list leaves out each guid that some cell's `removed` holds. That is
  a walk over all stored cells, on the tick today. The guids of live entities (`owned`) are needed on the tick,
  because they decide which pawns are saved.
- **The world's `Tombstones` grow with history as well.** `capture_save_with` clones the set.
- **Everything involved is owned, `Send` data:** `Value`, `Patch`, `CellDelta`, guids.
- **A loaded save already has the bytes.** `CellDelta::decode` checks that bytes with today's header are the one
  encoding of what they hold. Older bytes are not checked, and must not be reused.
- **`CellDeltas` hands out `&CellDelta`,** and tests in four crates use `get`, `set`, `take`, `iter` and equality.
- **`CellStore` is public.** A game may implement it, so a new required method would break that game.
- **`get_value` finds the component by comparing names,** each time. That is cheap in the bench, with few registered
  types, and dearer in a game.

## Decisions

**D1. Who encodes a cell that unloads: nobody, until a save.** Unloading stays as it is, with no thread. The delta
goes into the store behind an `Arc`, with room for its bytes. The first save that holds it encodes it, off the tick,
and later saves find the bytes. So a save encodes the cells that unloaded since the last one, and the live ones.

**D2. The decoded delta stays.** A cell that comes back needs no decoding on the tick, and the tombstones can read
`removed` directly. The price is memory: the decoded form, as today, and the bytes. The bench prints the bytes. The
module spec's "keep their delta in memory compressed" becomes work still to do, with that figure beside it.

**D3. Live cells: read on the tick, compare off it.** `TrackedSet::capture` is split into `read`, which needs the
world, and `EntityRead::apply`, which needs only the delta. An unload calls both at once, a save calls the second
later. One rule, one place, the same bytes.

**D4. Live cells are not sliced.** A save has to be of one moment. Spread over ticks, an item could be in a bag and on
the ground, or in neither.

**D5. Copy on write.** What a save holds never changes under it. A cell that activates while a save holds its delta
copies that one delta. The live baseline and the live cell's starting delta are shared the same way.

**D6. An encoding that fails belongs to its save.** It is still `SaveError::Cells` with the cell's id and the same
text, now in the ticket's outcome from the save thread. No file is written, the last good one stays, and the next
save tries again: a failure is not cached.

**D7. No break for a game's own `CellStore`.** `read_cells` is new and has a default that calls `save_cells`. Only
`PartitionCells` overrides it.

**D8. In a browser, or with no workers, all of it still runs in the tick.** But stored cells are encoded once, and a
loaded save brings its bytes with it, so there too the cost follows what changed since the last save.

**D9. A pointer a cell is accepted.** The capture still copies one `Arc` for each stored cell. The bench prints
10,000 cells to show what that is.

## Replacement text for the build spec

### GAME-83 A save's cost does not grow with the world's history

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-60, GAME-45, WPART-13 | todo |

**Goal.** An autosave in a streamed world cannot be seen, however long the game has been played.

**Read first.** `reviews/game83-ruling.md`, `reviews/game60-ruling.md`; `euc_world`'s `src/activate/persist.rs`;
`euc_gameplay`'s `src/save_world.rs`, `src/save_writer.rs`, and `CellStore`, `capture_save_with` and `Saves` in
`src/save.rs`; `tests/bench_save.rs`.

**Change.**

| File | Change |
|---|---|
| `euc_world` `src/activate/persist.rs` | `SharedDelta`, `EntityRead`, `DeltaRead`, `read_deltas`; the store shares. |
| `euc_world` `src/activate.rs`, `src/lib.rs` | Exports; the module docs. |
| `euc_gameplay` `src/save.rs` | `ReadCells`, `CellStore::read_cells`, `CapturedSave`; `Saves::capture` gives one. |
| `euc_gameplay` `src/save_world.rs` | `read_partition_cells`; loads hand their bytes on. |
| `euc_gameplay` `src/save_writer.rs` | `Captured::game` is a `CapturedSave`, finished inside the catch. |
| `euc_world` `tests/persistence.rs`, `euc_gameplay` `tests/save_cells.rs`, `tests/bench_save.rs` | Below. |
| Docs | Below, under Changes elsewhere. |

If `persist.rs` grows too long, the new types go into `src/activate/persist/shared.rs`.

**API.**

```rust
// euc_world

/// A cell's delta that is shared and not copied, with its bytes once somebody has asked for them.
#[derive(Clone, Debug)]
pub struct SharedDelta(/* Arc of the CellDelta and a OnceLock of its bytes */);

impl SharedDelta {
    pub fn new(delta: CellDelta) -> Self;
    /// [`CellDelta::decode`], keeping `bytes` when they are this build's encoding of the delta.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError>;
    /// The delta's encoding, made the first time. A failure is not kept.
    pub fn encoded(&self) -> Result<&[u8], WorldError>;
    /// Whether the bytes are there already.
    pub fn is_encoded(&self) -> bool;
}
// Deref to CellDelta. PartialEq compares the deltas, not the bytes.

impl CellDeltas {
    // get, set, take, iter, len, is_empty: as today, and:
    pub fn set_shared(&mut self, cell: CellId, delta: SharedDelta);
    pub fn iter_shared(&self) -> impl Iterator<Item = (CellId, &SharedDelta)> + '_;
}

/// Every cell's delta as of one tick, read but not yet compared. Owned and `Send`: finish it anywhere.
pub struct DeltaRead { /* stored: Vec<(CellId, SharedDelta)>, live: the reads, unplaced */ }

impl DeltaRead {
    /// What `Activation::capture_deltas` gives.
    pub fn finish(self) -> CellDeltas;
}

impl Activation {
    /// The part of [`Self::capture_deltas`] that needs the world.
    pub fn read_deltas(&self, world: &World) -> DeltaRead;
}
// And on WorldPartition. `capture_deltas` stays: `self.read_deltas(world).finish()`.

// euc_gameplay

/// What a [`CellStore`] read on the tick, and what is left to do with it.
pub struct ReadCells {
    /// As [`SavedCells::owned`]: needed at once, to leave these out of the pawns.
    pub owned: BTreeSet<EntityGuid>,
    /// The cells, ascending, and the global tombstones, sorted. Runs where the save is encoded.
    pub rest: Box<dyn FnOnce() -> Result<(Vec<CellDelta>, Vec<EntityGuid>), SaveError> + Send>,
}

pub trait CellStore: Send + Sync + 'static {
    // save_cells and load_cells as today, and:
    /// [`Self::save_cells`] in two parts, so that a save costs the tick only the first. The default does it all.
    fn read_cells(&self, world: &World, tombstones: &BTreeSet<EntityGuid>) -> Result<ReadCells, SaveError>;
}

/// A save as the tick took it.
pub struct CapturedSave { /* private: the SaveGame without its cells, and the ReadCells */ }

impl CapturedSave {
    /// Compares and encodes what the tick read.
    pub fn finish(self) -> Result<SaveGame, SaveError>;
}

impl Saves {
    pub fn capture(world: &World, kind: SaveKind) -> Result<CapturedSave, SaveError>;
}
```

`capture_save`, `capture_save_with`, `save_partition_cells` and `load_partition_cells` keep their signatures and
results. `Saves::capture` changes its result; only GAME-60's bench and `Saves` itself call it.

**Steps.**

1. **Split the capture.** `TrackedSet::read(shared, world, guid) -> Option<EntityRead>`, where `EntityRead` is one of:
   dead (authored or adopted); adopted, with its values; authored, with the baseline, the value now of each baseline
   path, and the values of the `always` paths. A path in the baseline has three outcomes, a value, none, or
   unreadable, and all three must survive the split. `EntityRead::apply(self, id, &mut CellDelta, &mut
   PersistCounters)` does the rest, word for word as `capture` does it. `before_write` calls both. No test changes.
2. **Share.** `Tracked::baseline` becomes an `Arc`, changed through `Arc::make_mut`. The store holds `SharedDelta`.
   `CellPersist::delta` is a `SharedDelta` with one way to change it, which makes it its own first and forgets its
   bytes. No other code may reach the delta mutably.
3. **`read_deltas`.** The stored ones into a `Vec`, a clone of the `Arc` each. For each live cell: its delta's `Arc` and
   the `EntityRead` of every entity it follows. `finish` applies the reads in guid order and drops empty deltas.
4. **Loads.** `load_partition_cells` uses `SharedDelta::decode` and `set_shared`, with the same errors as now.
5. **`read_partition_cells`.** On the tick, with the partition's lock: the check that persistence is on,
   `read_deltas`, `owned`, and `tombstones` copied once into a `Vec`. In `rest`: `finish`, the claimed guids, the
   bytes of each cell through `encoded`, the global list. `save_partition_cells` calls it and runs `rest`.
   `capture_save_with` passes the world's `Tombstones` by reference and does not clone them.
6. **`CapturedSave`.** Everything in `capture_save_with` but `rest`. `Captured::finish` calls `CapturedSave::finish`
   inside its `catch_unwind`, before `codec.encode`. `save_now` finishes on its own thread, as today.
7. **Measure.** If the case with no stored cells is over 1 ms in the container, resolve each component's name once per
   `read_deltas` and not once per entity: add `World::value_reader(&self, name: &str) -> Result<ValueReader,
   EcsError>` to `euc_ecs`, a `Copy` handle with `read(&self, world, entity) -> Option<Value>`. Give the figure
   before and after. Otherwise leave `euc_ecs` alone.
8. The bench, the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_read_finished_later_is_the_world_of_its_tick` | Changes after the read are not in it | A later read |
| `a_cell_that_activates_under_a_save_does_not_change_it` | D5, for a stored delta and for a live baseline | |
| `a_stored_cell_is_encoded_once` | Two saves: one slice, by address | A cell visited between: new bytes |
| `a_loaded_save_brings_its_bytes` | `is_encoded` right after a load | An older header: not until a save |
| `an_unload_and_a_read_agree` | 200 seeded runs: `finish` gives what the store holds after unloading | |
| `the_tick_encodes_nothing` | None encoded after `Saves::capture`, all after `finish` | |
| `cells_are_finished_on_the_save_thread` | `rest` notes its thread: `euc-saves` | No workers: the caller's |
| `a_delta_that_does_not_encode_fails_its_save_only` | `SaveError::Cells`, the old file whole | The next save |
| `a_store_without_read_cells_still_works` | The default, with the same bytes as `PartitionCells` | |
| `a_tombstone_a_cell_took_is_not_global` | A guid in a stored cell, one in a live cell, one in neither | |

- `the_scene_is_saved_whole` finishes its capture and expects what it does now.
- Every existing test of `euc_world`, `euc_terrain_cook`, `euc_voxel` and `euc_gameplay` passes with its expectations
  unchanged. `a_busy_partition_fails_the_save_without_waiting` still fails at the capture.
- **The bytes.** Once, by hand: write the save of `play()` in `tests/save_cells.rs` and of the bench's scene with this
  change and at `25b1f9d6`, and compare the files. They must be equal. Built says so, with their hashes. Do not
  add them as goldens.

**Bench.** `bench_save_snapshot` keeps its name, scene and row, and times `Saves::capture`, dropping the result outside
the timed part if the harness allows it, and saying so if not. Printed for the record, medians of 15:

- the capture with no stored cells, with 1,000 and with 10,000;
- the first `finish` with 1,000 stored cells, and the second;
- the bytes that the stored cells keep encoded;
- the longest tick while a source moves at 300 km/h through cells that are changed as they load, with a save every
  second and with none. This is the timing half of the "Save stress" row.

**Settings.** None. **Goldens.** None.

**Done when.**

- `cargo test -p euc_world`, `-p euc_terrain_cook`, `-p euc_voxel`, `-p euc_gameplay` with and without `world`, and
  `-p euc_narrative`; clippy with and without `world`; the wasm32 check; `check-plan`; `doc_freshness`.
- `bench_save_snapshot` in release in the container: at most 4 ms, with 2 ms the target. The case with 1,000 stored
  cells is at most 0.5 ms above the case with none.
- If a figure is missed, the WP still goes to `review`, and Built begins "Built (review; the snapshot row is not met)"
  with the parts of the capture timed one by one.
- "Person check:" the reference runner gives the row and the "Save stress" row. If the row is met there, GAME-60's
  `Person check:` line is answered too.
- The merge gate of `AGENTS.md`.

**Review.** Look hardest at: `EntityRead::apply` against the old `capture`, line by line; that nothing changes a
`SharedDelta` and leaves its bytes; what happens to the counters.

**Not in scope.** Compressing stored deltas in memory. Skipping live components whose change stamp has not moved,
which is the next step if a game has so many live entities that reading them is too slow. Loads off the tick.
Slicing. Items of streamed entities (GAME-82). A mission retry that hands cells back.

**Spec.** Gameplay-framework "Save/load in a streamed world", Performance budgets; world-partition persistence hooks.

## Changes elsewhere

- `docs/guide/saving.md`: the paragraph that begins "In a world that streams its cells the tick also encodes" goes,
  once the row is met. In its place: "In a world that streams its cells the tick also reads everything that is
  loaded, so a save costs more the more is loaded, and not the longer the game has gone on." Take out the advice to
  turn autosaves off, and the GAME-83 line under "Not built yet". In a browser the first save after a long time away
  from one still encodes what changed: say so in the sentence on browsers.
- Gameplay-framework spec: the bullet on compressed deltas says what is built, and that they are kept decoded with
  their bytes, "compressing them is still to do", with the bench's figure. A **Built (GAME-83, review)** paragraph. The
  2 ms snapshot goes out of "Still to do", and the compression stays there. GAME-60's paragraph loses its 85 ms.
- World-partition spec, persistence hooks: `read_deltas`, `SharedDelta`, and that a delta is encoded once.
- `euc_world`'s module docs: "The work happens as each entity is despawned" stays true for an unload. For a save it is
  now a read on the tick and the rest wherever `finish` is called.
- `progress.md`: the module's row.
- Built says `Provisional on: GAME-60` while that is at `review`.

## Must not

- Change a byte of a save file, `CELL_DELTA_VERSION` or `SAVE_SCHEMA`.
- Give `euc_world` a thread or a job for this, or do any encoding in an unload.
- Hold the partition's lock, or anything else of the world, in `rest`.
- Keep two versions of the capture's rules.
- Reuse loaded bytes that `decode` did not check to be this build's own encoding.
- Edit `engine/layers.ron`, `verify/`, `goldens`, `engine/ci`, `engine/supply-chain` or `euc_memory`.
- Shrink or change the bench's scene, or leave a part of the capture out of it.
- Mark the WP `done`, or GAME-60 with it.
