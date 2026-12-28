# PHYS-67: what a restore costs

Decision Maker (`claude-opus-5-6`), 2026-12-28, on `d7ceb59b0`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores that was busy with other work (load 12 to 15), with programs that were already built; (E) from the evidence handed in; (R) read.

**Approved with changes.** The restore is about twice as fast, I found no fault in the code by reading, and the split is right. The three gates are missed and go to PHYS-82. The changes are to one test and to texts. PHYS-67 may be `done` when changes 1 to 5 are in and "What closes it" holds. No further ruling is needed then, unless change 1 or 2 finds a difference.

| Question | Ruling |
|---|---|
| 1. PHYS-67 as "What a restore costs", and PHYS-82 | **Approved.** Leftover texts: change 4 |
| 2. The gates | **PHYS-67 may close with all three missed.** They go to PHYS-82 as they are, which must first show how it will meet them: change 3. Smaller patches are not asked for here |
| 3. The code | **Right, as far as reading shows** |
| 4. The test | **Good for what it compares, but not enough**: changes 1 and 2 |

## 1. The split

PHYS-67 was filed on a guess, that the backend's mass properties are most of the cost. The count says 13% for bodies apart and 5% for bodies in contact (E). To take down what does cost was the right answer to the package's aim. Bodies of the engine's own are a larger change with reasons of their own, and the order of first contacts belongs with them, because it goes by the backend's handles.

Earlier rulings name PHYS-67 for that order (`phys74`, `phys75`, `phys77`). They are history and stay as they are; from now on they mean PHYS-82.

## 2. The gates

Medians in milliseconds of `bench_snapshot_restore` and its kin, before and after by turns, three times (M):

| | Before | After | The table in the build spec (E) |
|---|---|---|---|
| Apart | 0.43, 0.46, 0.44 | 0.23, 0.22, 0.19 | 0.38 to 0.19 |
| Stacks of four | 1.45, 1.43, 1.44 | 0.83, 0.84, 0.81 | 1.39 to 0.80 |
| Over the corner of four regions | 6.5, 6.5, 10.0 | 2.5, 2.4, 2.6 | 6.3 to 2.3 |
| 64 there | 0.116, 0.120, 0.114 | 0.044, 0.048, 0.035 | 0.12 to 0.045 |

The shares agree with the table: about 0.5, 0.57 and 0.38. The last "before" over the corner is noise.

- **All three rows are missed**, and no text may call one met. `phys11c-route-ruling.md` gave these gates to PHYS-67; this ruling moves them to PHYS-82 unchanged. It does not change the budget row. That stays the owner's, as does the check on the reference machine that VER-20 carries.
- **The hard limit of 0.2 ms is not shown to be met.** 0.15 is worked out from another machine's speed and was not measured. Measured, it is 0.19 (E) and 0.19 to 0.23 (M), so it lies at the limit here. Change 3 has the text say so.
- **Smaller patches are not asked for.** They may save a tenth (E). That brings 0.6 to about 0.55 against 0.4, meets no gate, and costs a new number for what the step keeps. They fit PHYS-82, which may change that number anyway.
- **PHYS-82 is not sure to meet them either.** By the same count, the mass properties are 5% where bodies touch, and the row there needs a third off. The rest is said to be copying, which is not counted yet. So PHYS-82 must begin with a count, or it will repeat this package's mistake.

## 3. The code

All (R), unless marked.

- **`Chosen::has_of` and `forget_chosen`: the same as `places_of`.** Both the body and the collider are asked for with their generations. So a body or a collider that is gone does not match, and nor does a new one in its slot. The old form went over the body's present colliders, which is the same set. Pairs come in the order of their places, as they did after the sort. Joints are sorted afterwards in `keep`, and their order does not matter in a restore.
- **Forgetting after the loop, and not body by body, changes nothing.** Nothing in the loop reads a pair or a tie.
- **`settle_copies`: the same.** The short way is taken only for a copy that `sync_ghost` would not make again, and it does to it what `sync_ghost` would. One made since the last step goes the long way, which clears its mark as before. `is_changed` is now read from the old copy, but a copy that is made again has a new handle, and `settle_copy` finds nothing known of it either way.
- **`settle_touching`: the same.** Both ways take away the same pairs, and those with a side that is gone are left, so that their end is told.
- **Pairs that keep their sides: harmless.** A side holds the body, the entity, whether it is a sensor, and the material. No call changes the last two on a collider that lives. A change of entity goes through `grid_rebind_body`, which renames the sides of every pair.
- **`kind_here`: right.** The backend's type is another only while a step holds the body, and no snapshot is taken then. Freezing and thawing set both. The assertion in debug guards it, so the debug suites must run before this closes.
- **`is_static`: right.** It differs from the old form only for a body without metadata. Those are the bodies of static batches, which have no route in the grid and so never come here.
- **The kept parts after `w.restore`: the same.** What now runs between is the rewind record, which holds poses and no sleep, and the clearing of events and of the query tree. None of it reads what is kept. A region with kept contacts but no restored body put nothing back before either.
- **`rewind_jumps` by `hit_index`: right.** The record is made in the same call, asks only for those bodies, and then clears the set.
- **`is_among` needs the bodies in order.** The reader of bytes refuses others (`snapshot.rs`), and each region's list is sorted before its restore.
- **A small restore in a large world.** `Chosen::new` makes a list as long as all known bodies, once for each region in `forget_copies`. I looked for a loss there. `bench_restore_among_statics`, 20 bodies among 20,000 statics on regions, gave 0.10, 0.12 and 0.11 ms with the newest program and 0.14, 0.12 and 0.14 with an older one in the same folder (M). So there is no loss to see. I do not know for certain which commit the older one is of. Not to make the list where there is no copy would still be right, and is not required.

## 4. The test

`either_way_to_look_finds_the_same` compares the snapshot, the world after the restore, nine ticks and the touches, bit for bit, on no grid and on two. It has joints and bodies of two colliders. It passes (M), as do the other nine tests of `tests/replay.rs` and the nine of the snapshots program.

It leaves two things out:

- **Nothing goes or comes between the snapshot and the restore.** That is the case where the two ways could differ, and the one that question 3 asks about.
- **It compares two new ways, not the new with the old.** The short way for copies, the sides that stay, the guess at the next pair and the later kept parts are the same in both runs. A fault in one of them would show in both.

## Required

1. **Let things go and come in the test.** Add a case to `either_way_to_look_finds_the_same`, or a test beside it, on the same three grids. After the snapshot and before the restore: destroy a body that touches others, and make one in its slot; detach one of a dumb-bell's two colliders, and attach another; attach a collider to a body near an edge, so that its copy is made again; and make a joint. Go back with `restore_present`. Both ways must give the same bytes, ticks and touches. *Why:* the generations and the long way in `settle_copies` are otherwise only read.
2. **Compare with the code before, once.** Run the loop of that test, with change 1's case, on `073febe7a` and on the tip without `set_looks`. Print a hash of the snapshot's bytes, of the world's bytes after the restore, of the ticks and of the touches, for each grid and each share of the bodies. They must be equal. The program need not stay; put the result in the package's text. *Why:* it is the only check of the parts that have no switch. If one differs, find the cause before anything else, and come back if it is not a plain slip.
3. **The texts of the gates.** In PHYS-67: say that the column "On the machine of the table" is worked out and not measured, and replace "inside the limit" by "at the hard limit on this machine, 0.19 to 0.23". Say that the gates go to PHYS-82. In PHYS-82: its first step is a count of what a restore spends in contact and over a corner, copying included, with what each part of the plan is to save. Name the smaller patches there as one part. If the count shows that a row cannot be met, that goes to the owner as a budget question before the large change is built. *Why:* section 2.
4. **Texts that still name the old PHYS-67.** In `docs/game-engine/build/simulation/physics.md`: under PHYS-10e, "The row of 0.1 ms ... stays missed (0.30 apart ...): PHYS-67" is now PHYS-82's, with today's number; in PHYS-72's scope, "PHYS-67 would win little of it" means PHYS-82. In `docs/game-engine/modules/simulation/physics.md`, the paragraph of PHYS-17 says that the rest of the cost is mostly the mass properties: add that on the in-house step they were counted at 13% and 5%.
5. **The module's status.** Add PHYS-67 to the spec's Implementation status and to the module's part of `progress.md`, with the rows named as missed. `AGENTS.md` asks for both in the same change, and the branch has neither.

## What closes it

- Changes 1 to 5.
- `cargo test -p euc_physics -p euc_vehicles -p euc_netcode` with `test-faults`, in release **and** in debug. The debug run is not optional: `kind_here` and `restore_bodies` are guarded by assertions that only debug has.
- No golden changes. This package may change none.
- `cargo run -p xtask -- ci --affected --test-jobs 4` after a fetch of `main`.

## Not run

Nothing was built. I ran the two snapshots programs (the benches of both, the tests of the new one) and the newest `replay` program in the worktree. That one is newer than the sources of the engine but three minutes older than the last write of `tests/replay.rs`. The suites of vehicles and netcode, all debug runs, `xtask ci`, the profile by callgrind and the old code against the new were not run here.
