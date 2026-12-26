# PHYS-10d: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `ea752a326` (range `phys-10c..phys-10d`). It is the Decision Maker's ruling, not the owner's own.

**Approved with changes 1 to 7.** They are tests, documents and comments. No second look is needed if they are made as below, the new tests pass and the golden hash stays `6061d668`. The package stays at `review`.

| Question | Ruling |
|---|---|
| 1. Plain arrays in place of `euc_physics_simd`, AVX2 and Miri | **Approved**, and the changed specs with it, but for change 6 |
| 2. `bench_city_step` no slower than the backend's | **Met on three cores or more.** The default does not turn on that alone |
| 3. `bench_solve` | **Accepted.** Met in shares, as the step has it; missed in one call |
| 4. Islands over 1,024 bodies | **Deferred** to PHYS-65, P5, with a gate |
| 5. Kept contacts | **Accepted**, with change 2, and a word to PHYS-10e |
| 6. Golden hash `711f4e69` to `6061d668` | **Approved** |
| 7. Two wider bounds in `tests/step.rs` | The cause is right. **The form is refused** (change 3) |
| 8. Three rows in `allow.ron` | **Approved** |
| 9. `done` | **No**: PHYS-09d, 10a, 10b and 10c are at `review` |

The step is behind a hidden switch that is off, so nothing here reaches a game today.

## Required before merge

1. **The workers' test misses what the jobs share.** `any_number_of_workers_gives_the_same_bits` stands on one slab, and a body with one piece of ground under it is not weighed against others. What a job remembers of the ground, and hands on to whichever job is next, is never used in it.
   Add a world on tiles of height fields, with and without regions, and compare the events too. Tried here: 100 tiles, 700 bodies of every form, eight ragdolls and a lift, four worlds of 200 ticks: the same on 0, 1, 2, 3, 4 and 7 workers.
2. **Nothing tests that a kept contact cannot creep.** `what_creeps_is_looked_for_anew`: a box of 0.2 m without friction starts 10 mm inside a table's edge and slides off at 3 mm/s, 0.05 mm a tick. It tips at tick 152, with kept contacts and without. When the pose is taken anew each tick it tips at 410. Ask for 160.
3. **The bounds pass by their samples.** 200 tilts from 0.27 to 0.33 at 10 m/s, and 40 speeds near each of the test's for a cylinder on a mesh:

   | | PHYS-10c | Now |
   |---|---|---|
   | Deep, half, nine in ten, most, mm | 1.1, 13, 52 | 1.1, 14, 52 |
   | Hop at 0.1 m and 10 m/s, half, nine in ten, most, mm | 0.9, 2.2, 2.4 | 0.8, 1.3, 1.9 |

   So it is chance, and no worse than before, but 40 mm is not what it keeps to. Test the spread: 40 tilts, half under 2 mm, nine in ten under 20, all under 60; the other cases keep 2 mm. On a mesh 4 mm for cylinders only, and half of 40 speeds under 1 mm. A debug build may try fewer.
4. **The table of tests that differ**, in PHYS-10b:
   - `destruction_bulk`: `pieces_fly_over_a_region_edge` fails now and passed on PHYS-10c. Three pieces come to rest as a stack, the top one at 1.25 m where the test allows 1. All sleep. PHYS-11, the test.
   - `beside`, in release only and the same on PHYS-10c: `boxes_come_to_rest_on_a_floor_in_one_batch`, where a box sinks 16 mm, and `boxes_stay_on_rough_tiles_of_fields`, where 20 of 1,800 sink in tiles and 17 in one field, for none on the backend's step. PHYS-11.
   - The sentence that `boxes_come_to_rest_*` and `pieces_fly_over_a_region_edge` pass goes, and the same claim in the scope.
5. **The build spec:**
   - Cost: two cores take 10.4 ms and three 7.9. The city's gate is met from three up. `bench_solve` misses its gate in one call.
   - Known limits: a steep cylinder that spins fast lands up to 52 mm deep; a cylinder on a mesh hops by up to 3.1 mm, not 1.
   - PHYS-11: the condition under ruling 2, the heap of 4,000 and the 52 mm.
   - PHYS-10e: what a kept contact is depends on the pose it was found at. The `MPSN` section carries that pose, or a restored world and one that went on differ.
   - PHYS-65: 4,000 bodies in one island on four cores no slower than the backend, and a goal for the city on one.
6. **Texts that are not so.** The module spec's threading table: 64 pairs a job, not 256, and large islands are not split yet (PHYS-65). Its "SIMD": contacts are coloured, joints are not. The build spec: cloth works in eight lanes, and PHYS-10a's "PHYS-10d's scalar path runs it" goes.
7. **Comments.** `solve.rs`: contacts are solved by colour, not "in the order they are given". `world/step.rs`, step 3: a pair that has hardly moved is not asked again.

## Rulings

1. **Lanes.** The crate forbids `unsafe` at its root and cloth has worked like this since PHYS-12a. A build for the machine's own instructions, AVX-512 and FMA among them, gives the golden hash and the hashes of eight worlds of 240 ticks bit for bit. There is no second path to compare and nothing for Miri. If more speed is wanted later, wider lanes are open: a colour does not depend on them.
2. **The city.** Medians on a quiet machine of four cores, ms a step:

   | | Backend | 1 core | 2 | 3 | 4 |
   |---|---|---|---|---|---|
   | With ragdolls | 8.6 | 17.8 | 10.4 | 7.9 | 6.7 |
   | Without | 6.2 | 10.8 | 6.6 | 5.2 | 4.4 |

   Jobs were in this package's scope from the start, so they count. But on one core it takes twice the backend's time. A server with several worlds on one machine pays that, and so does a game whose other cores are busy: with other programs running, four cores took 14 ms here.
   PHYS-11 may start. Before the default turns, a person accepts the numbers for one and two cores, or PHYS-65's one-core half goes first.
3. **`bench_solve`.** Seen here: 7.5 to 7.9 in one call, 5.4 in 21 shares.
4. **One big island.** It is slower than the backend's, 11.6 ms for 8.1 by the implementer's numbers. Storms of debris are P5 work and the switch is off. The budget of 20,000 bodies in one area cannot be met without it, so it is not to be dropped.
5. **Kept contacts.** 120 heaps sleep after 4.6 s for half, 5.7 for nine in ten and 8.7 at the most; without them 4.8, 5.7 and 7.4; PHYS-10c 4.7, 5.6 and 7.1. Boxes on slopes, slow lifts and turntables, and balls, cylinders and capsules that roll at 3 to 50 mm/s are the same.
6. **The hash** changes as the order does. The kernel's tests pass with it, and what stands, sleeps and rolls has the same spread as before.
7. **The bounds.** As PHYS-10b's ruling had it for the towers: a test may not pass by its seeds.
8. **`allow.ron`.** Each takes a closure, calls it and keeps nothing. `Pool::lend` keeps what the closure makes, and its row says so.
9. **`done`.** README: only after every dependency is. The approval stands meanwhile.

## What holds

- **Snapshots and workers.** A snapshot taken without workers goes on bit for bit with five, in the same world and in a new one, on tiles, with regions and without.
- **Bodies with one piece of ground** may be left out: the same bits as when they are not, in eight worlds.
- **Allocation.** As many a step as PHYS-10c, on any number of workers: 53 and 52 in the same world.
- **Spare lanes.** What an empty lane works out, NaN too, reaches no body.

## Not blocking

- `Stepper::works` keeps a working memory for each share for good, as large as the largest island that ever had that place. PHYS-65.
- Balls and cylinders of 0.5 m near 10 m/s hop by up to 4.9 mm on tiles, before and now. The test's own speeds miss it.

## Not run

`xtask ci`, clippy and fmt (the implementer's word), ARM and WebAssembly. The debug suites were the implementer's run, read here: the old step passes all, and the new one fails what is in the table and in change 4. `beside` ran out of time there and was run here in release. The numbers for one island in a pit were not checked. Experiments were in worktrees that are gone.
