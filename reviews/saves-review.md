# Review: GAME-61, GAME-63 and TERR-42 on `saves-batch` (2026-12-28)

Decision Maker (delegated by the project owner). Read at `09c35487`: `a31ba139` (GAME-61), `99382ac6` (GAME-63)
and `09c35487` (TERR-42), against `reviews/saves-batch-ruling.md`. Nothing was built or run: the test results
are the coordinator's report.

**Ruling: accept all three. No finding blocks. The three departures you asked about are right, and one of them
corrects my text. Fix the small notes below in the batch's last commit; no second review is needed for them.
The WPs stay at `review`, provisional on their unfinished dependencies, until `xtask ci --affected --test-jobs 4`
passes.**

## The departures

- **GAME-61, `per_byte` stays 8,192: right, and my 12,288 was wrong.** The harness bounds "the largest single
  allocation one input may cause" (`euc_verify_harness`, `fuzz.rs:98`). A raw section copied out of the payload
  is a second allocation no larger than the first, so nothing needed raising. The probe measures the same thing.
- **GAME-63, a `Waiting` record beside a bag nobody placed: accepted.** The bag's slots are saved and the waiting
  items go to `unplaced`, so nothing is lost. The cost is note 1.
- **GAME-63, a `Left` record with no bag: accepted.** Saved as `unplaced` with no slots, it comes back as
  `Waiting`. The cost is note 2.
- **TERR-42, `TerrainError::BadFoliageTable(String)`: accepted.** `BadFoliage` holds a `&'static str`, and the
  message has to name the types that clash.

## What was checked

- **GAME-61.** The checks run in the ruled order, and decompression comes after both schema numbers. The section
  lengths must add up exactly to what is left, with checked sums, before anything is allocated for them.
  Formats 1 and 2 still read. Engine migrations run before the game's. A section used twice or out of range is
  `Corrupt`. No existing corpus file changed.
- **GAME-63.** Every ruled test is there. The 500-case conservation test requires each cause to leave something,
  so it cannot pass by doing nothing. `items_left` counts what the ruling says.
- **TERR-42.** The table check is at all three places that take a table: the scatter, the ground cover rules and
  the procgen bake. The gate test has its control over cooked ground, and the order test asserts that nothing
  is rebuilt.

## Small notes, in order of weight

1. **Say that an unplaced starting kit is kept.** Load, give the entity a bag with a kit, do not call
   `place_saved_items`, save, load and place: the player then has the kit and the saved items. That is the right
   way to fail, but a game should know. Add one sentence to the docs of `SavedItems::Waiting` and to "Saving
   items" in `docs/guide/items.md`: call `place_saved_items` in the tick the bag is given.
2. **Say what a save with leftovers and no bag does to a live bag.** It has slots to restore (none), so it
   empties the bag it is loaded onto and then adds `unplaced`. A save with no item record at all leaves a live
   bag alone. Add one sentence to the docs of `ItemsSave`.
3. **Tidy.** `docs/guide/items.md:134` is 139 columns: rewrap it. The GAME-61 and GAME-63 entries in
   `docs/game-engine/build/gameplay/gameplay-framework.md` have two blank lines after **Built**: keep one.

## Before the merge

The ruling's Done-when stands: the full suites of `euc_gameplay` and its dependants, then
`xtask ci --affected --test-jobs 4` after a fetch. If GAME-60 or TERR-03 change what these three built, their
own review covers it.
