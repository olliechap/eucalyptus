# GAME-60 review: background saves (2026-12-28)

Decision Maker (delegated by the project owner). Read: `51f9d734` and `e35b2d8e` on `saves-batch`, against
`reviews/game60-ruling.md`. Nothing was built or run by me; the test and bench figures are the implementer's.

**Ruling: accepted for `review` after one change, to the guide. The code needs none.** The snapshot row stays recorded
as not met. GAME-83 becomes the next gameplay WP after this batch.

## Must change

1. **`docs/guide/saving.md`, "Save without a hitch", first two sentences.** "The tick only copies the state … so an
   autosave does not stop the picture" is untrue in a world with streamed cells. There the tick also clones and
   encodes the delta of every cell that ever changed, which is what the 85 ms is. The note under "Not built yet"
   calls it "a save's copy" and gives no size, so a reader would not expect a hitch. Replace with:

   > The tick copies the state. A thread of the service's own encodes and writes the file, so a slow disk does not
   > stop the picture. In a world that streams its cells the tick also encodes every cell the player ever changed,
   > and that can be seen: about 85 ms for 1,000 cells of 40 changed things each, at every autosave and checkpoint
   > (GAME-83 mends it). Until then, set `autosave_interval_secs` to 0 there and save where a pause does not show.

   `checkpoint_saves` needs the same care, so name it too if the sentence allows. Under "Not built yet", point to
   this instead of saying it again.

## What was asked about

**The locking and the drop (`src/save_writer.rs`): right.**
- There is one lock, and it is never held while a save is encoded or written.
- `writing` is cleared and the outcome pushed under one lock before `notify_all`. So whoever waited for a slot finds
  its outcome, and no wake-up can be lost. Both waits re-check their condition.
- The thread holds only the shared state, never `Saves` or the world, so a waiting tick cannot deadlock with it.
- Shutdown is set under the lock. The thread empties the queue before it looks at it, and the drop joins.
- An inline save waits for the queue first, so swapping the pool in play cannot reorder a slot.

**The order of outcomes (`Saves::run`): right.** A failed capture goes through the queue and keeps its place. A load
waits for its slot, collects, and only then adds its own outcome. One small case: a save of another slot that ends
during a load is listed before that load. That is the order they finished in, which is what D5 promises.

**The guide.** Apart from the point above, I found nothing untrue. `finish`, `std::process::exit`, `take_outcomes`
while paused, the defaults and the browser case agree with the code.

**The ruled tests and controls are all there.** The Built text, the `Person check:` line and the `retry_mission` limit
are as ruled. No protected file is touched. `e35b2d8e` only wraps one line in a terrain test.

## Does 85 ms change when GAME-83 is built?

**Yes: its place in the order, not its milestone. It does not hold up this batch.**

- Nearly all of it is stored cells: 2.1 ms without them. If the cost is linear, that is about 0.083 ms per cell of that
  density, so the 4 ms limit is passed at about 23 changed cells. A player reaches that early in a streamed game.
  I expected this to be a late-game cost, and it is not.
- It comes back at every autosave and checkpoint, five frames long at 60 a second.
- It is not a regression. Those 85 ms were on the tick before, and the encoding and the disk were on top.
- So GAME-83 stays P5, and is built **next after this batch, before GAME-64**, and before a game with streamed cells
  ships saves. GAME-66 does not depend on it and goes ahead now.
- **2.1 ms with no stored cells is already over the 2 ms target,** though within the 4 ms limit. GAME-83 cannot meet
  its own gate by fixing stored cells alone. Add to its outline: "Without stored cells the capture took 2.1 ms in a
  container, so live cells must get cheaper as well, or be sliced." Its "whether live cells need to be sliced" is
  then a question of how, unless the reference runner shows less.
- GAME-83 needs a full ruling before it starts. The 6.6 ms of encoding is off the tick and is no concern.

These are container figures, medians of 15. The reference runner decides the row; a factor of twenty is not noise.

## Notes (no change needed)

1. **The guide's list of what is saved** leaves out the seat a rider is on. It could also say that a `Persistent`
   entity with no `WorldTransform` is skipped, and that autosaves and checkpoint saves leave outcomes too, so a game
   should call `take_outcomes` even if it only listens for its own ticket.
2. **`Captured::finish` drops the storage and the codec outside `catch_unwind`.** If the last handle to a storage goes
   there and its `Drop` panics, the thread ends with `writing` still set, and every later wait on that slot hangs.
   It takes a storage swapped in play and a panicking `Drop`. Moving both into the closure closes it, if you are in
   the file again.
3. **The save thread's memory has no tag.** Its counters reach the totals, but not under a gameplay name. No thread
   or system of `euc_gameplay` has one today, so this is not for GAME-60.
4. **A panic in an inline save is now an outcome** and no longer ends the game. That is an improvement; Built could
   say so.
5. **`a_retry_waits_for_the_checkpoint_save` waits 200 ms of real time** in a correct build. It cannot fail falsely.
6. **`dropping_the_world_finishes_its_saves` lets the write go before the drop,** so it proves the flush and the join
   and not a drop during a held write. The in-crate tests of the queue make that enough.
