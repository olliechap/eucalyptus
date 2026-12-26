# PHYS-63 and PHYS-64: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `75b9f2e5b` (branch `phys-64`). It is the Decision Maker's ruling, not the owner's own.

**Approved with changes 1 to 5.** One is a fault in the code with a one-line fix. The others are texts, and one of them tells games the opposite of what they must do. No second look is needed if they are made as below and the new test passes. Both packages stay at `review`.

| Question | Ruling |
|---|---|
| 1. `load.rs` mirrors the backend's rows | **Yes**, for every kind that `joint_of` makes |
| 2. Joints of held bodies are off for the step | **Approved**, with change 1 |
| 3. Joints break at other loads than before, in games that exist | **Accepted now**, with changes 2 and 3 |
| 4. The tests' tolerances | **Honest** |
| 5. The second body that stands still for one step | **Left**, as written |
| 6. `done` | **No**: a person marks it, and PHYS-10c is at `review` |

## Required before merge

1. **A joint can stay off for good.** `src/world.rs`, `turn_off_held_joints`.
   - It trusts `self.held`, which no snapshot holds and no restore clears. Hold a body, restore a full snapshot from before that, and step. The body is enabled again but is still in `held`, so its joint is turned off. After the step the joint is marked `DisabledByAttachedBody`. `release_held` then changes nothing, because the body is already enabled, so the backend never turns the joint on again.
   - Tried: a ball on a 1 m arm. One second later it has fallen freely, from 5 m to -0.09 m, with regions and without. With the new function switched off it swings as it should, at 4.83 m. So this commit brings the fault in. The in-house step does not have it.
   - Fix: skip a body in `held` that is enabled. Tried: 4.83 m again, and the joint tests pass with it.
   - Add the test: hold, restore, 60 steps, the joint still holds. On both steps, with regions and without.
2. **`docs/games.md` sends games the wrong way.** "Start from a quarter of the old" must be **four times the old** (the number of substeps, in general).
   - The old step read a quarter of the load, so a joint given 30 N broke at 120 N. To break at 120 N now it needs 120. A quarter of the old number would break sixteen times too early.
   - For a weld that bears a lever, a hinge at its limit and a rope, the old number says nothing. Those start from the load.
3. **A blow can be told as too much, not only as too little.** The type doc of `break_force`, the first bullet of "What it does not see" in PHYS-63, and `docs/games.md`.
   - The last substep's impulse is taken for all of them. So a blow in the last substep counts as many times as there are substeps, and a joint can break at a quarter of its number. The texts say only "less or not at all".
   - Tried, 200 falls or hits each, the most told in a run over the most there was:

   | | Substeps | Least | Half | Nine in ten | Most |
   |---|---|---|---|---|---|
   | 10 kg falls 1 to 1.4 m onto a rope | 1 | 1.00 | 1.00 | 1.00 | 1.00 |
   | | 4 | 0.03 | 0.06 | 4.00 | 4.00 |
   | | 8 | 0.03 | 0.03 | 6.42 | 8.00 |
   | 2 kg hits a welded 10 kg | 4 | 0.16 | 0.28 | 3.46 | 3.60 |

   - Say it in all three places. A game should not count on a joint of the backend's step breaking, or holding, at a given blow. A steady load is told right.
   - "Twice that and more for what is caught in a fall" misleads. The same 98 N weight pulled 1,400 to 3,100 N, 15 to 32 times its weight, and was told as anything from 98 to 12,400. Give those numbers, or mass times speed over the tick.
4. **`step_subset` does not turn joints off.** The module spec and PHYS-64's "As built" say that it does, and so does the commit message.
   - `step_subset` makes unlisted bodies kinematic, and their joints hold. Tried: a listed body on a joint to an unlisted one stays where it is for 60 ticks, on both steps. A frozen body is static.
   - Only `hold_body` and `hold_first_step` hold a body in this sense: netcode's predicted spawns, and a vehicle that is not there yet. Name those two in both specs. Put the commit message right if it can still be amended.
5. **`hold_body` and `hold_first_step` do not say what happens to joints.** Add to their doc comments that the body's joints hold nothing for that step, so what hangs from it falls for one tick.

## Rulings

1. **The rows.** Read against `joint_constraint_helper.rs`, `joint_velocity_constraint.rs`, `solver_body.rs` and `impulse_joint_set.rs` of 0.36.1. These agree: the order (locked angles, locked places, limits of angles, limits of places, the rope; drives apart); that only locked rows are taken out of others (a drive's bound is its greatest force times the step, so it is never one of them); the arm of the first body, the sign of the turn, and the masses of static and kinematic bodies.

   Tried: seven kinds, each against a moving body, a static one and a driven kinematic one, with a centre of mass off the middle and unequal inertia, 200 ticks each at 600 Hz.
   - Every kind but the rope is within 1.1% in force and 2.8% in torque.
   - The rope is within 4% with an even body. With an uneven one that whirls on a rope of 0.1 m it is up to 9% off, and over 4% in about 80 of 4,800 ticks. That is the pose after the tick for the one before, as the spec says.
   - At 60 Hz and four substeps, two bodies turning at up to 4 rad/s: half within 0.8%, nine in ten within 1.7%, the worst 5.3%. The spec's "some 3% on average" is on the safe side.
2. **Held bodies.** A body that is gone gives no joints. A joint that breaks in the step is skipped when they are put back. A joint that goes to another region is turned on there with its body. A full snapshot is a clone, so what the backend has yet to notice goes with it. With nobody held nothing is allocated. The order is that of a sorted set.
3. **Games that exist.** The package was planned to do this. The old numbers were wrong by the number of substeps, and for a rope, a lever or a limit they meant nothing. No other crate in this repository sets a breaking force. The cost grows with every game that tunes against the fault, so now is the time. A game meets it only when it moves its pin.
4. **Tolerances.** 5% on a steady load is far wider than the error. With the new function switched off, both held-body tests fail, and `random_worlds_do_not_stop_the_backend` stops at the backend's `unreachable!()`. So they test what they say.
5. **The one still step.** Seen with the first body held in both bodies' first step: the second stands still for one tick, then falls. Before this commit it stood still too, and then left at 65 m/s.

## Not blocking

- **An inertia of 0 about one or two axes** (`MassProps::Explicit` allows it), on a weld, hinge or slider to a static or kinematic body, is told torques of 1e12 Nm and more, once infinity, and forces of 5e5 N and more. Such a joint breaks at nothing. The old reading did the same, so it is no step back. Skipping rows that are nearly nothing after the others are taken out helps the torques but does not cure it. Add it to "What it does not see".
- **A full snapshot taken while a body is held**, restored after the hold has ended, leaves that body still for good, on both steps. The new function has no part in it. It needs a package of its own: a snapshot should carry who is held, which would also cure change 1 at its root.
- The panic's message is in the spec but not in the test. A word in `random_worlds_do_not_stop_the_backend` would help who next sees it.

## Not run

The full suites and `xtask ci`: they were running elsewhere at the time. From this crate the joint tests named above, `random_worlds_do_not_stop_the_backend` and all of `step_subset` were run, in debug. The hand run of seeds 0 to 599 was not repeated.

## What was done with it

All five changes are made, with `tests/joints.rs`, `a_restore_ends_a_hold`, for the first. The three that do not block are taken too: the inertia of 0 is in the build spec, holds in full snapshots are PHYS-66, and the test names the panic.
