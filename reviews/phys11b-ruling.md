# PHYS-11b: D6 joints

Decision Maker (Opus 5.6), 2026-12-26, read and tested on the branch before its changes. A delegated ruling, not Ollie's. (M) measured here in release, (R) read.

**Approved with changes 1 to 5.** No second look if change 1 gives the trial's numbers.

| Question | Ruling |
|---|---|
| 1. API | **Accepted**, with ends that give in-house only: type, `games.md` and spec all say so (R). Two traps need words (changes 2, 3) |
| 2. Spring by masses alone | **Accepted**; a constant stiffness is safe. Not said clearly enough (change 2) |
| 3. Angles | **Documenting is not enough where one way turns freely**: that is a swivel, and in-house does worse than the backend. Mend it (change 1). Refuse nothing. Two free ways beside one that is not: documenting is enough |
| 4. Hulls | **Accepted.** `from_convex_hull` calls `try_convex_hull` (R), so no hull changes. `parry3d` is pinned and in use, so not a new crate. When the backend goes, `euc_physics` joins its wrappers in `deny.toml` |
| 5. Status | **`review`, approved** once 1 to 5 are made. `done` only after PHYS-10d and PHYS-10e are |

**PHYS-09d, 10a, 10b, 10c.** 10a may be marked `done` now. The others may not yet: 09d depends on PHYS-09c, which is at `review` (R). 09c is approved, its changes are recorded as made, it has no person check, and its dependencies are `done`. If its merge (PR 1178) had a clean full check, which I did not verify, mark 09c, 09d, 10b, 10c in that order, in one change.

## Required before merge

1. **A swivel jams** (M). `solve/joint.rs`, `Row::look`. One way turns freely, the others are limited to 0.3 or locked; no gravity, 10 s:

   | Case | Backend | As built | Trial |
   |---|---|---|---|
   | Two limited, 10 rad/s: turned, of 100 rad | 99 | 44 | 100 |
   | The same: greatest lean | 0.13 | 0.51 | 0.13 |
   | One limited, one locked, 10 rad/s: turned | 9.7 | 8.8 | 100 |
   | Motor to 5 rad/s, two limited: slowest after 1 s | 4.93 | 0.40 | 5.00 |

   Where exactly one way of turning has neither lock nor stop, and it is no hinge, measure the others by where that axis points. `d6`, `joints`, `joints_random`, `ragdoll` and `ragdoll_drive` pass with it. Add `a_swivel_turns_all_the_way_round`, with and without a motor. Correct "Limits", `D6Desc`'s doc and `games.md`: this case is right in-house, and wrong near half a turn on the backend.
2. **Say how stiff an end is.** `types.rs`, `stiffness_hz`: k = (2πf)² / (1/m₁ + 1/m₂), about an axis with mean inertias. "Lower at the end of an arm" hides how much: 10 kg of inertia 0.1 on 1 m, at 8 Hz, sags 0.36 rad (M), since it swings ten times slower than told.
3. **Slow motors fall asleep, on both steps** (M). One that wants 0.3 rad/s stops for good after half a second; so does one that gains 2 rad/s² or less, on its way to 5. Giving the same drive again does not wake it. With `can_sleep: false` it runs. Say so at `AxisDrive`, `set_joint_drive` and in `games.md`, with a test on both steps.
4. **The brake eats motors, in-house only** (M). `build/simulation/physics.md`, "Limits" and PHYS-11c's scope. 100 kg hanging 1 m under a 30 Nm motor that wants 6 rad/s reaches 2.0; the backend 6.0. A hanging swivel at 3 rad/s stops after 1.1 rad. `a_motor_turns_a_hinge` has no gravity, so it cannot show this. PHYS-11c settles, before the switch, whether PHYS-10c's brake acts about the line of the load or on driven ways.
5. **The energy text is wrong about causes** (M). Same file, "Limits" and "Tests", and the test's doc. The test's own family, run to 20,000 seeds:

   | | In-house | Backend |
   |---|---|---|
   | As in the test | 11 gain, up to 33 times | 797, up to 11,400 |
   | Without drives | 20, up to 256 | 8, up to 1.26 |

   So "none gains" holds for those 3,000 seeds only. The worst cases (seeds 9722, 18281) slide up to 2 m with all turning free, and plain ball joints gain too, up to 3.5 times, so angles are not the only cause. Give these numbers and pass the undriven case to PHYS-11c. Also add the "Provisional on: PHYS-10d, PHYS-10e" line.

## Optional

- Where all three straight ways are locked, add the arm's own m·L² to the inertia behind `stiffness_hz`. It is constant too, and nearer to what is asked. Not tried. Decide before the switch, for it changes feel.
- Keep bodies of a running motor awake: a package of its own.
- `ecs.rs`: a NaN drive destroys the joint, a negative one leaves it (M). Make both leave it.

## Notes

- A greatest push holds: 24 sliders in a row, each at its most, pass 50 N by 0.06 (M).
- Soft ends on arms gained nothing in a minute, 2 to 60 Hz (M).
- A body put 0.9 m past a 30 Hz end leaves at 67 m/s (M). That is what a spring does; accepted.
- Change 1 does not reduce the random gains of change 5 (M).
- `MPSN` 3 changing before release: accepted (R).
- Not run: `xtask ci`, clippy, debug builds, benches, regions beyond the package's tests.

## What was done (the implementer)

Changes 1 to 5 are made, and the last optional one. With change 1 the first case turns 100 rad and the second 96. PR 1178's merge had a clean check of all 65 steps over every crate, so PHYS-09c, 09d, 10a, 10b and 10c are marked `done`.
