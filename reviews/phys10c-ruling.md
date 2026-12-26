# PHYS-10c: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `73ca58a11` (range `187c2d4fc..73ca58a11`).

**Refused as it stands: one joint with limits can throw its two bodies away at any speed, and so can a flat net of plain ball joints.** The design is right and stays: the joints of
an island solved together, limits by how the locks hold them, impulses kept. Changes 1 to 7 are needed, and **a second look** at 1 to 3, for they change the solver's pass and
the trial made here does not finish them.

| Question | Ruling |
|---|---|
| 1. The package | **Refused** until changes 1 to 7. In scope, deterministic, no allocation; snapshots go on bit for bit |
| 2. 30 ragdolls asleep within 5 s | **Met, restated**: half of the ways of dropping them within 5 s, nine in ten within 7, all within 12. The test is to say so (change 6) |
| 3. The table of tests that differ | **Accepted**, each for the package named |
| 4. `joint_brake` | **Accepted with change 4**: it takes the pull of a body's own going round for a load |
| 4. `Ties::brace` | **Accepted** |
| 5. 48 pushes for loops solved exactly | The number is **accepted**. What is solved under it is not safe yet (change 2) |
| 6. Breaking force | In-house is right. **The backend is mended in a package of its own**, before PHYS-11 turns the switch. Until then the API's doc says it (change 7) |
| 7. The cost | **Accepted behind the switch**, as for PHYS-10b. Changes 1 to 3 may add to it |

The step is behind a hidden switch that is off, so none of the faults reaches a game today.

## Required before merge

The trial is `/tmp/phys10c-review-trial.patch`, the tests `/tmp/phys10c-review-tests.rs` and `/tmp/phys10c-review-worlds.rs`. All six of the first file fail as built and pass with the trial.
With it `joints`, `ragdoll`, `physics`, `determinism`, `snapshots`, `step`, `solve_alloc` and 16 of `euc_vehicles`' ground tests pass, `ragdoll_drive` but for the row in the table, and
all the kernel's tests but `a_linkage_holds_a_load` (change 2). The heap of ragdolls sleeps as before, and the city takes 26.8 ms.

1. **Limits gain energy without end, or do not hold.** Two boxes on one well-made joint with limits, in the air, thrown and turning at 3 to 40 rad/s: of 1,500 ball joints 20 gained over a
   tenth, some to infinity within a few ticks, and 3 of 1,500 hinges. The backend: none. And a weight of 5 kg, 10 cm wide, on an arm of half a metre or more goes straight through its hinge's limits of 0.3 rad. Four causes:
   - `SHUT` takes a way for shut when under 1% of the body's own ease is left. A small body far from its hinge has less than that, and its limit then does nothing, or goes on pushing with what it had.
     A stop is solved with `left.max(own * SHUT)` instead of 0.
   - A stop's push is worked out as if the locks held, but the warm start, the new directions after `look` and the friction have just moved the bodies against them. The less is left, the more that error is blown up.
     So in every pass: friction, the tree, the stops, the tree.
   - Two joints between two bodies, or at one body, see each other's raw pushes. After each joint's stops its own locks take up what those did, before the next.
   - The stops of a joint are not square to each other. They are gone over five times by `with`, which costs next to nothing.

   Tests: `limbs_gain_nothing` (with the trial none of 3,000 gains anything), `a_limit_holds_a_weight_on_a_long_arm`.
2. **Loops solved exactly blow up when they are nearly straight.** Flat nets of ball joints held at their corners, 30 to 80 cm between knots, with up to 100 knots' mass or none:

   | Net | Over 10 mm apart as built, of 120 | With the trial |
   |---|---|---|
   | 3 by 3 | 3 | 0 |
   | 4 by 4 | 11 | 0 |
   | 5 by 5, just 48 pushes | 65, to infinity | 0, 1.6 mm at the worst |

   `a_net_carries_a_load` has one spacing, and 4 and 7 knots. What is left of a push after the others is known to about 1e-4 of its ease once it has been through the tree, and `LEFT` lets it by at 1e-5. The trial drops it under 3e-4. But then the
   hinged frame with 100 times a bar's mass gives 1.6 mm for a bound of 1, at any threshold from 1.5e-4 up, and at 1e-4 some nets still fly apart. So a fixed share alone does not do:
   the ease must be known better, or a dropped push be told by more than its size. Do not raise the frame's bound.
   Test: `nets_of_any_mesh_hold`, with `a_linkage_holds_a_load` as it is.
3. **Joints that cannot all be kept fling their bodies away.** Two or three joints between two bodies, not made to fit each other, reach 1e14 m/s and infinity. In the same test the backend stays under 350 m/s. A game's editor or a teleport makes such joints, and a server must live through them:
   in worlds on regions the speed then keeps `sync_ghosts` from ending. Of 200 worlds of random joints and changes 35 did not end in 4 s, 4 went non-finite and 75 passed 1,200 m/s.
   - The trial mends what is off at `push_speed` at the most, and gives a lock slack as it is off: up to 0.002 of the ease of the masses at 0.1 m or rad. Slack that does not depend on that makes nets and beams creep. Slack
     as a share of the push's whole ease lets a long arm come off.
   - With it no two bodies pass 31 m/s. Of the 200 worlds 12 still do not end, 1 goes non-finite and 17 pass 1,200 m/s. More bodies than two are not solved by it. A last guard on speed is allowed, if it touches nothing that began the tick slower and ends it under 500 m/s.

   Tests: `joints_that_contradict_fling_nothing_away`, and 200 random worlds that all end, finite, under 2,000 m/s and the same after a snapshot. The backend's fastest is 1,582.
4. **What goes round is braked.** The pull that keeps a weight on its way round a post counts as a load. At 1 m, 10 rad/s:

   | After | 1 s | 5 s |
   |---|---|---|
   | As built, m/s | 5.0 | 2.5 |
   | Backend (with its damping of 0.05) | 8.4 | 5.7 |
   | With the change | 9.96 | 9.86 |

   Take from the pull what the body's own turning about the joint needs, mass by arm squared by turning squared. A pendulum of a metre let go level then comes up to 0.21 of its length under level in 4 s, for 0.45.
   Fading the brake with speed was tried too: the bridge of planks then creeps by up to 27 mm. Test: `a_brake_is_for_loads_that_hang`.
5. **A lamp that sleeps breaks off.** `break_joints` divides the impulse of the last tick in which the bodies were awake by the length of this one. In a world that is not deterministic a tick of 1 ms breaks a joint that is ten times as strong as its load. (The
   backend does so at 0.1 ms.) `total` is 0 for what was not solved in the tick. Test: `what_sleeps_does_not_break`.
6. **The heap's test** asks for a median under 7 s and a most of 12, which is neither the gate nor what is reported. In release: 24 ways, half within 5.5 s, nine in ten within 7, all within 12.
7. **Docs.**
   - `JointDesc::break_force` and `break_torque`: on the backend's step a joint holds about four times what it says, and a `Distance` joint never breaks by force.
   - The build spec: "a push that others do already is none", "limits", "a load brakes", the numbers for nets, and the tests, as they are after the changes. "Free bodies on every kind of joint gain no energy" was tried without limits on turning; say so until change 1's test is in.
   - "A weight on a metre loses 7% of its swing a second" is right for small swings. Add: 22% on 0.3 m, so a lamp on a short rod is still in some ten seconds.
   - "Known limits": those under "Not blocking".

## What holds

- **Snapshots and workers.** In every random world that ended, restored at tick 150 in the same world on three workers and in a new one, all went on bit for bit for 150 ticks, with bodies and joints made, destroyed, teleported, held, pushed and put to sleep.
- **No panic** in them.
- **Heavy loads on light links.** 100 kg on ten links of 10 g: 3.9 mm apart at the worst. The backend's comes off at 100 g. At 1 g, and for two weights whirled about each other on links of 10 g, it blows up as built. With the trial it gains nothing, and comes apart at 1 g.
- **Breaking.** To 2% of the weight for a weld, a ball joint and a rope.
- **Momentum** is kept by everything here, the brake and the friction with it.
- **Limits in odd places.** Equal, all round, past half a turn and up to a turn and a half out they hold as they should. At 100 rad out a ball joint turns for ever; the backend holds such limits at odd places.

## Rulings

2. **The heap.** 48 ways, seen here: 4.7 s for half and 5.8 for nine in ten, none awake at 15 s. The backend: 7.7 s, and 4 of 24 never. The heap falls for a second and sleep takes its own time after that, so 5 s for the slowest of a chaotic pile was never a number to test.
   What the gate was for, that heaps of ragdolls sleep and do so soon, is met with room. No more work is asked for.
3. **The table.** Run here on the new step: `seams`, `step_subset`, `detection`, `ground`, `telemetry`, and part of `unreached`. What failed is in the table, for the causes it gives. The new row is right: only full snapshots have the joints' impulses until PHYS-10e.
4. **The brake.** It is no physics, but it makes nothing move that would not, and the bridge needs it. It may stay until PHYS-11 has judged it by the feel. Of 16 places for the car on the bridge two creep over the test's 10 mm as built (14.6 at the worst; the backend's 10.6), and one with change 4 (12). The test passes by its place; its bound may go to 15 mm if it tries all 16.
   **Brace.** It lasts for a tick, takes only from what no substep could follow, and what the links lose is too little to see: two weights on light links keep their turning to 0.2%.
5. **The cap.** Without the exact part the hinged frame falls down and the swing and ring fail; with it a net of 25 or 36 loops is 4 to 6 mm apart where the backend's is 200 to 280. 361 loops take 12 ms a tick against 0.5: PHYS-10d's.
6. **Breaking.** The API says newtons, so the backend is wrong and not the new step. To mend it is to change when things break in games that exist, once, and it is better done before the switch than by it. It is not this package's: rule 1.
   The package: impulse times substeps on the backend, a rope's among them, a line for games in the notes, and PHYS-10c's strength test on both steps.
7. **The cost.** Seen here 25.0 ms against 9.0, and 18.6 against 6.4 without ragdolls. PHYS-10d's gate stands: no slower than the backend.

## Not blocking

- A net with more loops than are solved exactly may open for a moment, over 5 cm in 12 of 720 with the trial and once by 2 m.
- Every loop left over goes through all bodies again when the order is made. PHYS-10d.
- **The backend panics.** In one random world of 200, on regions, `rapier3d` reached an `unreachable!()` in `interaction_groups.rs`, by a joint both of whose bodies it took for fixed. That is the step games use today. It is not from this package; file it by itself. Seed 168 of `/tmp/phys10c-review-worlds.rs` with `IH=0`.

## Not run

`xtask ci`, clippy, the debug suites on the old step (the implementer's word), all of `unreached` (stopped at 55 s with one named failure), `beside`, `regions`, `rewind` and `destruction_bulk`, and `euc_vehicles` past `ground` and `telemetry`. Not tried: joints under `step_subset`, on frozen bodies, across a region's edge by
design, and random worlds with masses over a hundred to one. Experiments were in release and were taken out of the tree.
