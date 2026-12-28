# PHYS-82: whether the engine's own bodies may start

Decision Maker (`claude-opus-5-6`), 2026-12-28, on `2798cfc67`. A delegated ruling, not the owner's own. (M) counted here from the callgrind files handed in; (E) from the evidence handed in; (R) read. Nothing was built or timed.

**The large change does not start now. The first contacts' order and the patches (82a) may, and so may a new part that the count points to: the copies over edges (82d).** 82b and 82c wait for a new count after those.

| Question | Ruling |
|---|---|
| 1. The large change | **Not now.** The count is sound; what it is said to save is not shown |
| 2. The split | **82a approved. 82d added. 82b waits with 82c**, for alone it is risk without gain |
| 3. The order | **NETC-59, 82a, 82d, a new count, then 82b and 82c if it bears them out** |

## 1. Why not now

The totals and the backend's shares agree with the raw files (M). The savings do not follow from them:

- **Instructions are not time.** The table takes a share of the instructions as the same share of the milliseconds. In contact, copying is 19% of the instructions but 78% of the writes that miss the last cache (M). So 0.38 against 0.4, and 1.4 against 1.5, on a machine where nothing was run, show neither row to be met.
- **"No masses until the next step" moves work and does not save it.** A rollback always steps next. The bench stops before that, so it would pass while a player gains nothing.
- **All of the backend's share is counted as saved.** Poses in arrays must still be written.
- **Over a corner the plan leaves the largest part alone.** Copies are about 45% there (E), and three quarters of the poses set are theirs too: 6,000 of 8,000 a turn (M). Each of the 2,000 bodies is copied into all three other regions, because every dynamic body within 64 m of an edge is (`SEAM_MARGIN_M`, R). None of this needs bodies of our own.
- **The gain is small for the risk.** About 700 lines in some 23 files, shared with Rapier's step (E), for 0.1 to 0.3 ms with 2,000 bodies restored. The case of 64 predicted bodies takes 0.045 ms already (E).

**The rows stay as they are, and missed.** 0.1 ms apart is likely to need 82c. 0.4 in contact is not shown to be in reach. 1.5 over a corner may be met by 82d. A row that is still missed after the new count goes to the owner as a budget question, before 82c is built. Nothing waits for that answer now.

## 2. The parts and their gates

Times are by turns with the code before, in release, on one machine. "The table's machine" may be named only for what was run there.

**NETC-59 (S), first.** Players can meet its fault today, and it touches none of this. It may also run beside 82a. Its own tests are its gate.

**82a (M). The order of first contacts, and smaller patches.** They land together, so that the number of what is kept rises once. The order goes by the engine's handles, which stay when a body changes its region.
1. The 150 heaps over a corner go back bit for bit, from before they have settled too, and so do the tries of `what_is_gone_is_left_out`. If some do not, the cause is named and it comes back here.
2. No bit changes without a grid. On a grid, goldens change only by the order, and each is listed.
3. A patch that has a round point goes back bit for bit. Bytes with the old number are refused, and hostile ones never panic.
4. `bench_city_step` and `bench_heap_step` are no more than 2% slower. No restore is slower.

**82d (M), after 82a. Fewer and cheaper copies over edges.** Look first at copying a body only where something in the other region can be reached in the tick. `SEAM_MARGIN_M` itself stays, for cooked statics depend on it.
1. Bits, touches and events are the same as after 82a, with fast bodies, large ones, joints and sleepers at an edge. If a bit must change, it comes back here.
2. Over the corner, 1.5 ms or less is the aim. At least a quarter off is needed to land.
3. The city's step on a grid is no slower.

**The new count, after 82d.** Milliseconds and not instructions alone; and a restore **with the first step after it**, before and after. For 82c, a trial of the array layout by itself, timed on 2,000 bodies, stands in for the worked-out column.

**82b (M) and 82c (L) wait.** They may start, by a new ruling, if that count shows at least 30% off a restore with its first step, or if a game shows that it needs it. Then:
- *82b:* no bit and no golden changes on either step; no bench is more than 1% slower. It lands only when 82c is approved.
- *82c:* the three rows, never over 0.2 ms apart; restore with its first step faster by what the count promised; `bench_resim_window` and the city no slower; all suites on both steps, in release and debug, with Rapier's bits unchanged.

Each part ends with the suites of physics, vehicles and netcode in release and debug, and `xtask ci --affected`.

## Required in the texts now

1. Split PHYS-82 in the build spec as above, with 82b and 82c waiting for the count.
2. Under the count: say that the savings take instructions for time, that the masses are put off and not saved, and replace "no row is out of reach" by "not shown". Add the 6,000 copies.

## Not run

No build, test or bench. Not checked: that the order is the only cause of the heaps' differences, and how many copies 82d can spare.
