# GAME-60 ruling: background saves (2026-12-28)

Decision Maker (delegated by the project owner). Read: `05e1ac21` on `saves-batch`, after GAME-61 and GAME-63.
Nothing was built or run. Amends the GAME-60 points of `reviews/saves-batch-ruling.md`.

**Ruling: GAME-60 stays one WP, size M. A save is captured on the tick, then encoded, compressed and written on one
thread that `Saves` owns, not on kernel jobs. Keeping the deltas of unloaded cells cheap is a WP of its own, GAME-83,
because it changes `euc_world`. GAME-60 adds `bench_save_snapshot` and records what it finds; GAME-83 has to meet the
row.** No `engine/layers.ron` edit, new crate, third-party crate, setting, file format change or golden.

## Findings that shape the ruling

- **A kernel job can run on the tick thread.** `JobHandle::wait` and the end of a scope both call `Shared::help`,
  which takes any queued job of any priority. Physics ends scopes on `SimJobs` every tick. When the workers are busy,
  that wait can pick up the save, with its `sync_all`. KERN-11d (help by priority) would fix that, and is not here.
  So the outline's "on kernel jobs" cannot promise its own gate, "no main-thread hitch over 2 ms".
- **One chunk per job helps only the compression.** Building the payload, the hash and the file write remain one
  long piece. Nobody waits for a save except a load, so there is little to gain from splitting it.
- **The file bytes cannot differ.** `SaveCodec::encode` is a pure function of the `SaveGame`. The same call on
  another thread gives the same file.
- **`SaveGame` and `SaveCodec` are owned, `Send` data.** Only `storage`, a `Box<dyn SaveStorage>`, cannot be shared.
- **`DirSaveStorage` uses one temporary name per slot.** Two writers of one slot would spoil each other's file.
- **`save_now` takes `&World`,** so whatever it waits on needs its own lock.
- **`retry_mission` reads `saves.storage` directly** (`euc_narrative/src/mission.rs`, `load_checkpoint_save`) and
  treats any error as "no save". Unchanged, it would quietly go back to the journal's own snapshot, or to an older
  file, while the checkpoint is still being written.
- **The tick's cost grows with every cell ever changed.** `capture_deltas` clones the whole store, and
  `save_partition_cells` then encodes every delta, both on the tick. The store holds them decoded, not compressed.
  Moving compression away does not touch this.
- **`bench_save_snapshot` does not exist.** The row and its baseline do (2 ms, 4 ms at most).
- **`euc_platform` is an allowed dependency:** L0, below `euc_gameplay` at L4, and already linked through the kernel.
- **Existing tests keep their ticks.** `tests/framework.rs` uses a pool with no workers. That runs inline (D3).

## Decisions

**D1. One thread, not jobs.** `Saves` owns a thread named `euc-saves`. It takes captured saves in the order asked
and does each one whole: encode, compress, hash, write. This replaces "go to jobs" in the saves-batch ruling. A
waiting tick can never be handed its work, and saves finish in the order asked, across all slots, with no further
rule. The thread starts with the first background save and ends with the `Saves`.

**D2. Capture stays on the tick,** at the end of `gameplay.saves`, participants included. A captured save takes the
codec and the storage as they are at that moment, so a game that changes them later does not change a save under way.

**D3. When a save runs inline.** In the background only if the world has a `SimJobs` whose pool has workers and is in
`JobMode::Normal`. Otherwise on the spot, with the outcome in the same tick, as today. That covers the browser,
ordered replays and small tests. If the thread cannot be started, warn once and run inline.

**D4. What waits.** `save_now`, `load_now`, a requested load and `retry_mission` wait until every save asked for that
slot has ended. They wait on a condition variable and run nothing meanwhile. The save thread takes no lock of the
world, so the wait ends when the disk does. `save_now` waits and then does its own save on the calling thread.

**D5. Every ticket gets one outcome.**
- A capture that fails joins the queue as an error, so that outcomes of one slot keep their order.
- A panic in the codec or the storage is caught and becomes `SaveError::Io`. The thread goes on to the next save.
- `Saves::run` collects finished saves at its start and after each wait. `take_outcomes` collects too, so a paused
  game can still ask. Outcomes are in the order they finished, which need not be ticket order between slots.

**D6. No save is lost at the end.** Dropping `Saves` finishes the queue and joins the thread. `Saves::finish` does the
same wait for a game that must not exit yet. `std::process::exit` loses what is queued: say so in the docs.

**D7. At most four saves wait or run.** A fifth makes the tick wait for the oldest, with a warning. A stall is better
than memory that grows with a slow disk, or a save that is dropped without a word. A constant, not a setting.

**D8. Nothing in the simulation may read an outcome,** `is_saving`, or whether a wait was needed. The docs of
`SaveOutcome` say so. A load applied by request still lands in the tick that handles the request.

**D9. The snapshot row is measured here and met in GAME-83.** Do not leave cells out of the bench to make it pass.

## Replacement text for the build spec

Replace the GAME-60 entry in `docs/game-engine/build/gameplay/gameplay-framework.md` with:

### GAME-60 Background saves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-16, GAME-61, GAME-49 | todo |

**Goal.** A requested save costs the tick only its capture. Encoding, compressing and writing happen on a thread of
their own. No save is lost, reordered within its slot, or read before it is written.

**Read first.** `reviews/game60-ruling.md`. Module spec: "Save/load in a streamed world", Performance budgets.
`euc_gameplay/src/save.rs` from `SaveStorage` and `Saves` on, `src/save_world.rs`, `saves` in `src/plugin.rs`.
`euc_narrative/src/mission.rs`: `retry_mission`, `load_checkpoint_save`. `euc_kernel`: `JobHandle::wait`, `help`.

**Change.**
- `euc_gameplay/src/save_writer.rs` (new, private): `SaveWriter`, the queue, the thread, the waits.
- `euc_gameplay/src/save.rs`: `Saves::storage` becomes `Arc<dyn SaveStorage>`; `capture`, `read_slot`, `finish`,
  `is_saving`; `save_now`, `load_now`, `run` and `take_outcomes` use the writer. Correct the note on
  `DirSaveStorage` that `euc_platform` has no `write_atomic`; the storage itself stays as it is.
- `euc_gameplay/Cargo.toml`: `euc_platform` moves from the dev-dependencies to the dependencies, for `spawn_guarded`.
- `euc_narrative/src/mission.rs`: `load_checkpoint_save` calls `saves.read_slot`.
- `euc_gameplay/tests/background_saves.rs` and `tests/bench_save.rs` (new), `euc_narrative/tests/mission.rs`.
- `docs/guide/`: a short page or section, "How do I save without a hitch, and quit safely".

**API.**

```rust
pub struct Saves {
    /// Shared with the save thread. A direct `write` here is not ordered with the saves asked for; to read a slot,
    /// use [`Saves::read_slot`].
    pub storage: Arc<dyn SaveStorage>,
    // the other public fields as now
}

impl Saves {
    /// The world as a save holds it now, with nothing encoded or written.
    pub fn capture(world: &World, kind: SaveKind) -> Result<SaveGame, SaveError>;
    /// The file in `slot`, after every save asked for it has ended.
    pub fn read_slot(&self, slot: &str) -> Result<Vec<u8>, SaveError>;
    /// Waits until every captured save has ended. A request no tick has handled yet is not captured.
    pub fn finish(&mut self);
    /// Whether a save of `slot` waits or runs. For a "saving" sign; the simulation must not read it.
    pub fn is_saving(&self, slot: &str) -> bool;
}

// src/save_writer.rs
pub(crate) struct Captured {
    pub ticket: SaveTicket,
    pub slot: String,
    pub kind: SaveKind,
    /// A capture that failed goes through the queue too, so its outcome keeps its place.
    pub game: Result<SaveGame, SaveError>,
    pub codec: SaveCodec,
    pub storage: Arc<dyn SaveStorage>,
}

impl SaveWriter {
    /// Queues `save`, or does it on this thread when `background` is false or no thread starts.
    pub fn submit(&mut self, save: Captured, background: bool);
    pub fn wait_slot(&self, slot: &str);
    pub fn wait_all(&self);
    pub fn is_saving(&self, slot: &str) -> bool;
    /// The outcomes since the last call, in the order they finished.
    pub fn collect(&self) -> Vec<SaveOutcome>;
}
```

**Steps.**
1. `SaveWriter`: one mutex over the queue, the slot under way, the finished outcomes and a shutdown flag; one condition
   variable for new work and one for finished work. The lock is never held while a save is encoded or written. A
   save leaves "under way" and its outcome is added under one lock, so a waiter that wakes can collect it.
2. The body of the thread and of an inline save is one function: `game?`, `codec.encode`, `storage.write`, in
   `catch_unwind`.
3. An inline save first waits for what is queued, so that a pool swapped in play cannot reorder a slot.
4. `Saves::run`: collect; count time; ask for the autosave and the checkpoint save; then the requests in order. A
   save: `persist_unidentified`, `capture`, `submit`. A load: `load_now`, collect, then its own outcome.
5. `save_now`: `wait_slot`, `capture`, encode, write. `load_now`: `read_slot`, then as now.
6. `Drop` of the writer: set the flag, wake the thread, let it empty the queue, join it.
7. The thread's memory tag and counter flush: as the other engine threads do (`euc_kernel`'s worker loop). If that
   needs `euc_memory`, it is L0 and already linked.

**Tests.** A storage that keeps a log of its calls with their threads, and holds a write until the test lets it go. No
sleeps. Those that need to see a thread waiting are unit tests in `save_writer.rs`, with a count of waiters.
- `a_background_save_is_the_inline_save`: the same world on pools with 0 and 2 workers. Equal bytes. The write ran on
  the tick's thread in the first and on another in the second.
- `a_tick_does_not_wait_for_a_save`: 60 ticks pass while the write is held, with no outcome. Then `finish`, and
  `take_outcomes` gives it.
- `a_save_holds_the_world_as_it_was`: the write is held, the pawn moves 10 m and a participant's value changes. The
  file has the old values. Control: a second save has the new ones.
- `saves_of_a_slot_finish_in_the_order_asked`: A, B, A, A, with the third's capture made to fail. Outcomes in that
  order; slot A holds the last save.
- `a_load_waits_for_its_slot`: a requested load, `load_now` and `read_slot`, each while a write of that slot is
  held. The helper lets the write go once a waiter is counted, or when a read comes first, which fails the test.
  A load of another slot does not wait.
- `save_now_waits_and_then_writes`: the slot ends with the `save_now` one.
- `a_failed_write_is_reported_and_the_old_file_stays`, with `DirSaveStorage` in a scratch folder. The next save
  succeeds.
- `a_panic_in_the_storage_is_an_outcome`: `Io`; the next save succeeds; a wait on the slot ends.
- `dropping_the_world_finishes_its_saves`: three queued, the world dropped, all three slots readable.
- `a_fifth_save_waits_for_the_first`: never more than four held.
- `with_no_workers_the_outcome_is_in_the_same_tick`, and the same for `JobMode::Deterministic` and `Shuffle`.
- `a_background_save_changes_no_state`: 300 ticks with an autosave each second on 0 and 4 workers. Equal physics state
  hashes and pawn states at every tick.
- In `euc_narrative/tests/mission.rs`, `a_retry_waits_for_the_checkpoint_save`: the checkpoint's write is held when the
  mission fails; the retry applies that save, shown by its playtime. Control: reading `storage` directly does not
  find it. GAME-49's tests pass unchanged.
- Existing: `framework`, `save_format`, `save_cells`, `save_items`, `save_roundtrip`, `fuzz` pass unchanged.

**Bench.** `bench_save_snapshot` in `tests/bench_save.rs`, `#[ignore]`, with `exclusive()` and `measure`, and
`required-features = ["world"]`. It times `Saves::capture`, which is all a save does on the tick. The scene: a pawn
with 32 item stacks, 25 live cells of 40 entities with a field changed in each, and 1,000 stored cells of 40
changed entities. Print beside it, without recording: the same with no stored cells, and the time of `encode`
with the file's size.

**Settings.** None. **Goldens.** None move.

**Done when.**
- `cargo test -p euc_gameplay --features world` and `cargo test -p euc_narrative`, with `background_saves` 20 times.
- Clippy on both with all targets, with and without `world`; a wasm32 check of `euc_gameplay`.
- The bench in release, its figures and machine in **Built**. If the median is over 4 ms, the WP still goes to
  `review`; **Built** begins "Built (review; the snapshot row is not met)", and **Still open** has "Person check:
  `bench_save_snapshot` is over its 4 ms limit. GAME-83 brings it down, or a person accepts it."
- `cargo run -p xtask -- ci --affected --test-jobs 4`.
- Implementation status and "Still to do" in the module spec, and `progress.md`, say what is built.

**Review.** The lock order and the drop in `save_writer.rs`; that nothing in the tick reads an outcome.

**Not in scope.** What capture costs, and compressed deltas in memory (GAME-83). Loads off the tick. Saves split over
several jobs. A thumbnail. Handing streamed cells back on a mission retry: `retry_mission` calls `restore_save` with
no `CellStore`, as before; name it in **Still open**.

**Spec.** Gameplay-framework "Save/load in a streamed world", Performance budgets.

### GAME-83 A save's cost does not grow with the world's history

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GAME-60, GAME-45, WPART-13 | todo |

**Scope.** Outline, split from GAME-60 by `reviews/game60-ruling.md`; expand before starting. On the tick, a save clones
and encodes the delta of every cell that ever changed. Keep the delta of a cell that is not live in its encoded form,
shared and not copied, so that a capture takes a pointer for each and reads only the live cells; compress it off the
tick. To settle: who encodes when a cell unloads, given that activation is sliced and has no thread; how
`stored_deltas`, `CellDeltas` and `load_deltas` change for their callers; the removed guids a save needs from each
delta without decoding it; where a delta that fails to encode is reported; whether live cells need to be sliced as
well. Gates: `bench_save_snapshot` within 2 ms, 4 ms at most, in GAME-60's scene; the timing half of the Save stress
row, no hitch over 2 ms on the main thread while saving at 300 km/h; saves byte for byte as before.

**Spec.** Gameplay-framework "Save/load in a streamed world", Performance budgets; world-partition persistence.

## Changes elsewhere

- Module spec, "Save/load in a streamed world": "serialises the dirty set on a background job" becomes "on the save
  thread". "Still to do": compressed unloaded-cell deltas and the 2 ms snapshot are GAME-83.
- GAME-64 and TERR-38 stay after GAME-60. GAME-64's `save` returns the ticket and does not wait.
- GAME-83 is free on `origin/main` and `saves-batch`. I could not see the ids in open pull requests: check them.

## Must not

- Hold the writer's lock while encoding, writing or calling a participant.
- Give the save to `SimJobs`, or wait for it with `JobHandle::wait`.
- Capture on the save thread, or let it touch the `World` or the partition.
- Drop or merge a queued save without an outcome for its ticket.
- Edit the budget row, `verify/baselines` or `engine/layers.ron`.
- Call the row met from the case with no stored cells.
