# PHYS-13b: debris at scale

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `32a41d85d`. A delegated ruling, not the owner's own. (M) measured for the ruling, in release, in a copy of the commit, on a busy machine: trust the ratios; (E) from the evidence handed in; (R) read.

**Approved with changes: one kept test, one bench line, and text. No fault was found in the step's code.** The budget row stays as it is. The package may be `done` with the row recorded as **missed and carried**, not as met. No further ruling is needed.

## 1. The scope holds, with one test missing

**Passing over frozen pairs is right.**
- A pair of two unchanged static bodies had no effect in the old code either. Every way back into the list (kind, collider count, pose, a removed or modified collider, a restore, a reused slot) has it made anew (R).
- A wider random test than the kept one: 150 seeds, each with and without a 64 m grid, 260 ticks, with collider swaps at the same count, sensors, teleports, `step_subset`, restores, a kinematic pusher, new statics in reused slots and 3 workers. Hashes and events were equal to `set_all_pairs(true)` in every tick (M).
- The kept test is a real one: of five faults put into the code it fails on three, and the other two changed nothing in the wider test either (M).

**"Leaves the active list at once" is met on the in-house step**, which has no such list. It is not with `physics.backend: rapier`. That is acceptable where the texts say so.

**The far squares are right, but nothing kept them so** (change 1). A 200 m train over 2,000 statics, turned and with colliders up to 50 m off centre, 12 seeds: 316,018 passed over, none wrong, 2,488 copied or dropped (M). The scope asked for kept bounds or an index and has neither: every loose static is still passed, more cheaply. At 1.7 ms for 40,000 in a rare step, and nothing added to a snapshot, that is accepted.

## 2. The budget row stays, and the miss is carried

- "About 20,000 active dynamic bodies near the player" is a hard requirement in `physics.md`, so only the owner changes it.
- The miss is real: 212 ms on one core, shared perfectly over 14, is 15 ms, over three times the hard limit (E). No tuning of this step closes it.
- It is carried to PHYS-14 (GPU cosmetic debris) and, for the figure on the reference machine, to VER-20.
- One question is the owner's: are the 20,000 meant for the CPU's step, or for GPU debris with a smaller row for the CPU?

The shipped cap is not shown to be safe either. Medians over the first 60 ticks of the storm (M):

| Pieces | One core | Four busy cores |
|---|---|---|
| 500 | 3.8 ms | 2.3 ms |
| 1,500 (`destruction.max_active_debris`, client) | 11.1 | 7.4 |
| 5,000 | 44 | 30 |
| 20,000 | 246 | 168 |

## 3. `DebrisLod`: right as cosmetic and client-only

It was simulated with noise, spikes, a fixed load and new debris arriving. **Its five numbers stay.** Three steps is what `destruction.md` says, and it does not swing to and fro. What it does badly is accepted for cosmetic debris if it is written down:
- It drifts down: with 10% noise and other work at 2.5 of 3.0 ms, 22 to 51 pieces stay where 180 to 375 would fit.
- It cannot tell what is slow. If the rest of the step is over the target, debris goes to one piece. After two slow seconds, 1,500 take 29 s to come back.
- "Client-only" is not enough: a cosmetic piece that touches a predicted or shared body changes that body when it freezes.
- It can stop pieces in mid-air.

## 4. The changes, all made

1. A kept test for the far squares, against `set_all_pairs(true)`, that fails when a static's reach is left out.
2. 1,500 pieces in `bench_debris`, and in the Measured section.
3. The argument on cores put right, and 1,500 no longer offered as the answer.
4. The Measured table says what moves in each row, and what the frozen pieces take of the 4.5 ms.
5. "Costs a step nothing" corrected in `bulk.rs` and PHYS-13a.
6. `DebrisLod`'s doc says what it must not be used for and what it does not do.
7. DEST-07 depends on this package and has its rules; `destruction.md` limits freezing by time to a client's cosmetic pieces.
8. The miss is recorded here, in PHYS-14 and in VER-20, with the owner's question.

## What closes it

- The changes are in.
- The debug suites of `euc_physics` and `euc_vehicles` pass on both steps.
- `cargo run -p xtask -- ci --affected` passes on the final commit, after fetching main.
- PHYS-13a, PHYS-10d and PHYS-53 are `done`.
