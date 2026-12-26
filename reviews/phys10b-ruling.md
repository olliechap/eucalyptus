# PHYS-10b: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `94494d447` (range `70fc7751b..94494d447`).

**Not to be merged as it is: a ball that rolls slowly against a wall stops the server (change 1).** With changes 1 to 5 it is approved. No second look is
needed if they are made as below, the tests named pass, the kernel's golden hash stays, and nothing else changes.

| Question | Ruling |
|---|---|
| 1. The package | In scope, deterministic, and sound but for changes 1 to 3 |
| 2. The changes to PHYS-10a's kernel | **Approved.** Change 1 mends a fault that was in the approved kernel |
| 3. `solve::spread` | The rule and its numbers are **approved**, with change 2 for a blow between bodies that bounce |
| 4. The tests that differ | **Each may wait** for the package named |
| 5. 20 mm for the askew towers | **Refused as it stands**: it passes by its seeds (change 4) |
| 6. No sweeps until PHYS-11 | **Accepted**, and S2 is met |
| 7. The cost | **Accepted behind the switch.** `physics.backend` keeps its default until PHYS-10d has won it back |
| 8. Two rows in `allow.ron` | **Approved** |
| 9. `MAX_MASS` | **Approved** in every world |

The step is behind a hidden switch that is off, so none of the faults reaches a game today.

## Required before merge

Changes 1 to 3 were tried here together. With them `tests/step.rs` (20), the kernel's 23 tests with the golden hash unchanged, and the new tests all pass, in
release. `euc_vehicles` was not run with them. The trial is not in the tree: `/tmp/phys10b-review-trial.patch`, with the tests in `/tmp/phys10b-review-tests.rs`.

1. **A resting ball panics the step.** What a wall pushes a ball with dies away tick by tick, to 6e-40 N s in the case caught. `inverse` in `solve.rs` makes infinity
   of such a number, `Row::new` multiplies it by a gap of 0, and `clamp` in `rub` panics on the NaN, in release too. One of 200 balls rolled at a wall at
   0.05 to 1.65 m/s did it, at tick 24, and so did one of the first 60 worlds of random changes. Bodies of 1e-37 kg do it at once.
   - `inverse` gives 0 for anything under `f32::MIN_POSITIVE`.
   - `rub` limits the twist by `.max(-most).min(most)`, so that no number can stop the server there.
   - Test: `a_ball_lies_by_a_wall`.

   With it: none of 400 balls, none of 900 random worlds, and none of 588 runs with two bodies of 1.2e-38 to 1e30 kg at up to 1e15 m/s.
2. **A struck ball does not pass the blow on.** Two balls touch and one is struck at the other at 5 m/s. The other holds it "with all else standing still", so the
   blow becomes a force, and a force does not bounce:

   | Restitution | As built | At once | The backend | With the change |
   |---|---|---|---|---|
   | 0.5 | 2.50 and 2.50 | 1.25 and 3.75 | 1.25 and 3.75 | 1.25 and 3.75 |
   | 1 | 2.50 and 2.50 | 0 and 5.00 | 0 and 5.00 | 0 and 5.00 |

   A push acts at once if it is a blow and what it drives the body against may move and bounces. A blow is a push of more than twice the
   last tick's, so `Known` keeps the size of the last one. "Drives against" is a point that presses or overlaps, in a patch with restitution between two bodies that are not
   fixed, met by the push faster than the solver's `bounce_speed`. Without the word "blow" a stack of bouncy boxes falls under 30 times a box's weight.
   Tests: `a_struck_ball_passes_the_blow_on`, `a_bouncy_stack_stands_under_a_load`.
3. **A tiny tick throws a stack.** Impulses are scaled by new over old substep without a limit, as PHYS-10a's ruling asked; that was this review's omission. Part of an impulse
   is what pushes an overlap out, which does not shrink with the tick. A tower of five in a world that is not deterministic, one tick in so many tiny and the rest 1/60 s:

   | Tiny tick | One in | Fastest box as built | Limited to 8 | The backend |
   |---|---|---|---|---|
   | 0.1 ms | 2 | 2.2 m/s | 0.04 | 0.09 |
   | 1 µs | 20 | 9.7 m/s | 0.03 | 0.09 |
   | 1 µs | 2 | 294 m/s | 0.03 | 0.09 |

   Scale up by 8 at the most. At 1 ms and over nothing changes. Test: `a_tiny_tick_throws_nothing`.
4. **The towers' bound.** 60 other askew towers leaned 29.4 mm at worst and 14.9 at the ninth of ten. An exactly straight one leans 31.4 mm, which nothing tests. The doc's "asleep on the way they stay leaning by up to 16 mm" is
   the luck of 12 towers. The cause given is right, though: kept awake, the same towers are within 2.7 mm at 10 s, and the straight one within 5.5. So the solver meets
   PHYS-10a's bar and sleep comes too early for it. Test the two apart, with the straight tower among them: `can_sleep` off, 10 mm at 10 s; on, 40 mm. Test:
   `towers_lean_no_more_than_they_may`, beside or in place of the lean in `askew_towers_sleep`.
5. **The build spec:**
   - "As built", the fourth point: a blow between bodies that bounce acts at once (change 2). "Any other moves its body at once" is not the whole rule.
   - "Tests": the towers' numbers (change 4), and the new tests.
   - "Known limits": add the three under "Not blocking".
   - PHYS-10a's "As built": one line on change 1, as the fault was the kernel's.

## What holds

- **Snapshots and workers.** 900 worlds of random changes: bodies made, destroyed, thrown, teleported, pushed, frozen, let go, held and put to sleep, colliders added and
  taken off, a lift and a sensor, a third of them on regions. Restored at tick 200, in the same world on three workers and in a new one, all went on bit for bit for 200 ticks.
- **Against the backend** in 200 of those worlds: 26 bodies had their centre pressed over 0.2 m under the floor's top, 21 on the backend. Nothing non-finite.
- **Freezing and holding.** Stacks frozen or held before they ever touched stand when let go, though the tree makes no pair of two statics.
- **After an absurd speed** of up to 1e38 m/s on one body of a pile, the others stand and move as before.
- **Towers.** Kept awake for 30 s they stand. The backend's fall.

## Rulings

1. **The kernel.** `Round` with an axis and `upright` for any number of points are right: the point that turns with the body lies on the axis, and the way out changes only as the axis tips. 400 coins and drums thrown
   spinning on their rims gained at most 0.05% in a tick; on the backend 219 of 400 gained over 0.1%, and 1% at most. `push` and `spin` add an acceleration and nothing else.
2. **`spread`.** It never changes how much a body is pushed, only when, so where it is wrong a body is late by half a tick's way. The exceptions are blows that bounce (change 2).
   - *12 sweeps.* 1,000 pushes on a sheet, a car's box, a cube, a plank on two blocks and a pole, against 1,000 sweeps: 18 of the 851 that are held were taken for not held (2 on the plank, 16 on the pole), and none the other way. That error is the safe one: the push acts at once, as on the backend.
     24 sweeps leave one. 12 may stay.
   - *10% left.* `tests/step.rs` passes with the same numbers at 5, 20 and 50%, and at 4, 8 and 24 sweeps. Neither is tuned.
   - *It is needed.* Without it three boxes with 10 times a box's weight on them shift by 21 cm, and at 30 times they fall. With it: 0.1 and 0.2 mm.
3. **The tests that differ.** Run here on the new step: `unreached`, `step_subset`, `seams`, `detection`, part of `beside`, and three of `euc_vehicles`. The ones that failed are those of the table, for the causes it gives.
   Those three vehicle tests pass on the old step. The heap that settles late was tried in four others for 60 s: the swings do get smaller, by half or more, where the backend's mostly grow. PHYS-11 owes an answer to each row in its name before the switch turns.
   A test that asks for what has gone (`unreached`'s two, `beside`'s count) is changed then, not dropped.
4. **No sweeps.** The spec and the module spec both say it. A ball of 0.1 m thrown 50 times at a wall 10 cm thick with `Ccd::Swept`: none through at 20, 29 and 35 m/s, 6 at 45 and 18 at 60. The backend lets none through.
5. **The cost.** Seen here: city without ragdolls 17.7 ms against 6.0 and 14.4, nested 0.87 and 0.79 ms, a snapshot 0.96 ms against 2.0. That is three times the backend, and half of it is detection, so PHYS-10d cannot win it back in the solver alone.
6. **`allow.ron`.** Both functions take a closure, call it in their own loops and keep nothing, which is what "call-only" says.
7. **`MAX_MASS`.** No physical body comes near it, nothing in the repository uses more, and the refusal names the limit. No least mass is needed with change 1.

## Not blocking

- **One hard blow on a stack.** The top of five boxes knocked down once at 10 m/s jumps 6 cm, and at 20 m/s the stack shifts by 15 cm. At once it does not jump, as contacts expect no knock again. The backend's jumps 13 cm at 10 m/s and its stack falls at 20. PHYS-11.
- **A push off centre on a box that slides** each tick loses up to 6% of its friction. Through the centre it is exact. PHYS-11.
- **A blow under 1 m/s** between touching balls does not bounce, where the backend's does. It is `bounce_speed`'s doing.
- **The backend's list of changed bodies** grows by a handle a body and is copied in every full snapshot. PHYS-10e, as the spec says.

## Not run

`xtask ci`, clippy, the debug suites on the old step (the implementer's word), all of `euc_vehicles`, and `destruction_bulk`, `regions`, `snapshots`, `ragdoll`, `determinism` and `physics` on the new step. `beside` was stopped at 100 s
with the two named failures in it. All experiments were in release but for the older suites, and were taken out of the tree. `cargo` will build `euc_physics` again, for its files were touched and put back.
