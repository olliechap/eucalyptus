# PHYS-65 and PHYS-66: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run on `9d9a7e0f9` (PHYS-66) and `65dc26bae` (PHYS-65). It is the Decision Maker's ruling, not the owner's own. Measured in release on four cores.

**PHYS-66: approved with change 1**, to texts. **PHYS-65: approved with changes 2 to 5**: one constant, one test, texts and a new package. No second look is needed if they are made as below, the new test passes and `xtask ci --affected` does. Both may then be marked done by this ruling.

| Question | Ruling |
|---|---|
| 1. Fit to merge | **Yes, with the changes.** No fault in PHYS-66's code; one in PHYS-65's (change 2) |
| 2. Parts by bisection, not colours | **Accepted** |
| 2. One big island on four cores | **Gate met**: 10.5 and 10.7 ms for the backend's 12.6 and 13.0 |
| 2. The city on one core | **Missed. It becomes PHYS-72** (change 5), and does not hold this package |
| 3. Passes that end early | **The idea is accepted, the threshold is refused.** The exception for loops is right and not enough (change 2) |
| 4. `MPSN` versions 1 and 2 without the joints' names | **Accepted** |

PHYS-65 is on the in-house step only, which is off. PHYS-66 is on both, so it reaches games.

## Required before merge

1. **PHYS-66, texts.**
   - The last paragraph of its section ("And, from `reviews/phys10e-ruling.md` ... It should, and wake them") tells as a fault what is now mended. Move it into the scope, in the past tense.
   - `MPSN` version 3 has another layout than the version 3 on `main`, under the same number. Say so in `snapshot.rs` and in the section: until the in-house step is the default, version 3 may change and bytes of it are good for the build that wrote them only. PHYS-11c gets the line that its layout is fixed before the switch.
2. **PHYS-65, `EVEN` from `5e-4` to `1e-4`** (`src/solve/motion.rs`). At 0.5 mm/s what limits or heavy loads hold trembles where it lay still before. See the table below.
   The comment is wrong twice: it is twice as many radians, not half, and the passes left out are not worth less: small steps add up, as in loops. Say that instead.
3. **PHYS-65, a test of the spread** in `tests/joints.rs`, in release: 60 arms of 2 to 10 hinged links with limits of 0.03 to 0.15 rad and 1 to 10 links' mass at the end, and 60 tables on four welded legs under 4 to 400 kg, 15 s each. At least 22 arms and 23 tables fall asleep. At `1e-4` it is 28 and 27, at `5e-4` 10 and 18. Both take 5 s together.
4. **PHYS-65, texts**, in the build spec and where the module spec repeats them:
   - The new threshold, 0.1 mm/s and 0.2 mrad/s. "Passes that change nothing" is "that change little".
   - What it is worth: nothing that can be measured in `bench_city_step`, and about 7% once the city has settled. Measure the 15.0 ms again.
   - Limits: half of such arms and tables never sleep, with all passes too (the backend's do worse). A pit of 1,300 boxes in parts sleeps later than whole: half in 8.4 s for 7.1, the last of 24 in 39 s for 23.
5. **PHYS-72, "The in-house step on one core"**, P5, L, depends on PHYS-65. Gate: `bench_city_step`, with ragdolls and without, no slower on one core than the backend, by turns on one machine; `bench_heap_step` of 1,000 and 4,000 too. No bit changes without a test of the spread of what sleeps. It starts with a profile, and says what PHYS-67 would win of it.
   PHYS-11c's condition names PHYS-72 in place of "PHYS-65's one-core half": a person accepts the numbers for one and two cores, or PHYS-72 goes first.

## Passes that end early

Asleep within 15 s, of 240 worlds of each kind:

| | All passes | `5e-4`, as it stands | `1e-4` | `5e-5` |
|---|---|---|---|---|
| Arms on limits, a load at the end | 123 | **56** | 113 | 121 |
| Tables on welded legs, a load on top | 124 | **80** | 119 | 123 |
| Bridges of planks, a loose box of 1 to 100 planks | 237 | 224 | 233 | 233 |
| Settled city on one core, ms (backend 7.5 to 7.8) | 16.9 to 17.1 | 15.0 to 15.3 | 15.8 | 16.1 |

- An arm of ten links on limits without a load lay still after 4 s in the solver's own tests, and at `5e-4` trembles at over 100 mm/s without end.
- Chains with 10 to 1,000 links' mass that rest on an edge, ragdolls under 100 to 1,500 kg, ragdolls hung over a ledge and chains in a heap under a box: no difference that matters at any threshold. The tree is solved exactly, so chains do not need the passes. 100 heaps of 30 ragdolls: half in 4.7 to 4.8 s and all in 7.8 to 9.5 at each.
- *Tried*: no early end while a limit is pressed. It mends the arms and not the tables, and takes the whole gain away, for ragdolls that lie press their limits. A second pass always: mends nothing.
- With `1e-4` the solver's tests, `joints`, `joints_random`, `ragdoll`, `ragdoll_drive`, `energy`, `step`, `determinism` and six suites of `euc_vehicles` pass on the in-house step. At `5e-5` `ragdoll_pile_settles` misses its 8 s by its one start, which is chance.

## What holds

**PHYS-66.** Without the wake, and without the holds in the snapshot, its tests fail. The holds are per region and move with a body. The names of joints are bounded by the data when read, and one that names nothing is passed over. The world's own files and netcode write no such bytes, so what versions 1 and 2 leave out reaches no game today.

**PHYS-65.**
- *Same bits.* The cut goes by places and then by index, a total order. A block of 1,500 bricks on a moving lift, with regions and without: the same on 0, 1, 3 and 4 workers, and it rides as it does whole. Shares are sorted by size and then by where they start, which is unique.
- *"Changes no bit" is so.* With the early end off, 200 ticks of heaps, ragdolls and tiles, with regions and without, hash as on `9d9a7e0f9`.
- *Memory used again.* `Row` and `Link` keep old numbers now. Filled with NaN and nonsense before each use, they give the same hashes.
- *Allocation.* None in 50 warm ticks in parts, on no workers and on three.
- *The tests bite.* Without the contacts across parts the block does not stand. The block of `tests/step.rs` is cut in four in every tick.
- *`unsafe`*: none.
- *The five that fail on the in-house step* assert the backend's own defaults, hashes, versions and loads, and are in PHYS-10b's table. `detection_alloc`, blank in the evidence, passes.

## Not blocking

- Shares go out by their number of bodies. A ragdoll costs several times what as many boxes do, so it goes too late. PHYS-72.
- An island with one joint is never cut, so one ragdoll in a heap of thousands puts it on one core. PHYS-72 looks at it.
- Arms on limits and loaded tables that never sleep are older than this package. PHYS-11c judges them with the feel.

## Not run

`xtask ci`, clippy and fmt, debug builds, `euc_netcode`'s tests (`--affected` has them, and PHYS-66 asks for them), ARM and WebAssembly. Experiments were in worktrees that are gone.
