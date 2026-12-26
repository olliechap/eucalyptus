# PHYS-10c: review and ruling (Decision Maker, 2026-12-26)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `73ca58a11` (range `187c2d4fc..73ca58a11`).

**Approved at `955611971` with five named changes to documents and tests, and no third look** ("Second look", at the end). It was refused at `73ca58a11` until changes 1 to 7 were made. They are.

**The first look:** refused as it stood, for one joint with limits could throw its two bodies away at any speed, and so could a flat net of plain ball joints. The design was right and stays: the joints of
an island solved together, limits by how the locks hold them, impulses kept. Changes 1 to 7 were needed, and **a second look** at 1 to 3, for they change the solver's pass and
the trial made here did not finish them.

| Question | Ruling |
|---|---|
| 1. The package | **Refused** until changes 1 to 7; approved at the second look. In scope, deterministic, no allocation; snapshots go on bit for bit |
| 2. 30 ragdolls asleep within 5 s | **Met, restated**: half of the ways of dropping them within 5 s, nine in ten within 7, all within 12. The test is to say so (change 6) |
| 3. The table of tests that differ | **Accepted**, each for the package named |
| 4. `joint_brake` | **Accepted with change 4**: it takes the pull of a body's own going round for a load |
| 4. `Ties::brace` | **Accepted** |
| 5. 48 pushes for loops solved exactly | The number is **accepted**. What is solved under it is not safe yet (change 2) |
| 6. Breaking force | In-house is right. **The backend is mended in a package of its own**, before PHYS-11 turns the switch. Until then the API's doc says it (change 7) |
| 7. The cost | **Accepted behind the switch**, as for PHYS-10b. Changes 1 to 3 may add to it |

The step is behind a hidden switch that is off, so none of the faults reaches a game today.

## Required before merge

The trial was a patch that was not merged, with six tests and a program of random worlds. All six tests fail as built and pass with the trial.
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
- **The backend panics.** In one random world of 200, on regions, `rapier3d` reached an `unreachable!()` in `interaction_groups.rs`, by a joint both of whose bodies it took for fixed. That is the step games use today. It is not from this package; file it by itself (PHYS-64).

## Not run

`xtask ci`, clippy, the debug suites on the old step (the implementer's word), all of `unreached` (stopped at 55 s with one named failure), `beside`, `regions`, `rewind` and `destruction_bulk`, and `euc_vehicles` past `ground` and `telemetry`. Not tried: joints under `step_subset`, on frozen bodies, across a region's edge by
design, and random worlds with masses over a hundred to one. Experiments were in release and were taken out of the tree.

## Second look (2026-12-26)

By `claude-opus-5-6`, read and run at `955611971` (range `73ca58a11..955611971`), in release.

**Approved, with changes A to E. No third look: they are documents, a comment and two tests that pass as the code is.**

| Change asked for | Ruling |
|---|---|
| 1. Limits | **Met.** Better than the trial: by the free bodies no pass overshoots |
| 2. Loops nearly straight | **Met.** `LEFT` is a better answer than dropping pushes, and the frame's bound stands |
| 3. Joints that contradict | **Met.** The 200 worlds of the first look all end, finite, the same after a snapshot, 434 m/s at the most |
| 4. Brake, 5. sleeping joints, 6. the heap's test | **Met** |
| 7. Docs | **Met but for A to C** |
| Friction 0.5 | **Accepted** until PHYS-11 judges the feel |
| The guard | **Accepted** as a last guard. It is a speed limit too, and is to be called one (B) |
| PHYS-63 | **Filed as meant** |
| PHYS-64 | **Filed as meant but for the world that shows it** (D) |

### Required before merge

- **A. Numbers that are not so.** `docs/game-engine/build/simulation/physics.md`:
  - "Any share from 1e-5 to 1e-3 does": 1e-6 to 1e-4 do. At 2e-4 the hinged frame moves at 1.2 mm/s and fails its test, at 5e-4 the net of `a_net_carries_a_load` does too. Say that 1e-4 is the most.
  - Cost: the city takes 28.3 ms a step here, for the 24.4 written, where the backend takes 9.3. The ragdolls are 9.7 of it, not 6.2. That is accepted for PHYS-10d to win back, as before.
  - "**Reviewed.** ... all made. SECOND" ends in a word that was to be filled in.
- **B. Known limits to add**, in the same section. The module's spec says that joints which contradict each other "fling nothing away": say that they are stopped at 500 m/s.
  - Limits give under a load down a long chain (first table below).
  - A weld bears so much and no more. Ten boxes of 20 cm bear 20 times a box's mass at the end and come down at 50; twenty bear 10 and come down at 20.
  - Nothing speeds a body on a joint up past 500 m/s, gravity and engines among them. While the guard works, the joints of the whole island begin anew in each substep, and its limits then hold several times worse.
- **C. A comment.** `Stop::with` in `joint.rs` still says that its own is 0 where the locks have shut it. It is 1% of the body's own ease at the least.
- **D. PHYS-64** is to name its world: seed 75 of `random_worlds_go_on`, with both in-house switches off, stops at the `unreachable!()`. It is the only one of seeds 0 to 599.
- **E. Two tests**, both tried here and passing:
  - `a_blow_does_not_fling_limbs`: a ragdoll that stands is hit from 16 sides by 1,500 kg at 100, 300 and 400 m/s, by 50 kg at 400 and by 10 kg at 900. No limb passes twice the speed of what hit it. At `73ca58a11` limbs reached 18,684 m/s at 300, and 1e15 at 400. Nobody had
    seen that, and no test would show it coming back.
  - `a_weld_bears_a_load`: ten boxes with 20 times a box's mass at the end stay within 5 mm for 10 s.

### What was tried

**Limits by the free bodies** do converge more slowly, but do not blow up, and on the way they never bend as far as the backend's. A chain that starts level, its joints limited to 0.1 rad, the last link heavier than the others; the largest bend after 5 s, and on the way:

| Links, load in links' masses | Now | First version | Backend |
|---|---|---|---|
| 3, 10 | 0.10, 0.18 | 0.14, 0.25 | 1.40, 2.54 |
| 3, 100 | 0.84, 0.84 | flew apart | 1.38, 2.52 |
| 10, 1 | 0.10, 0.30 | 0.12, 0.19 | 0.47, 2.67 |
| 10, 10 | 0.50, 0.60 | 0.22, 0.37 | 1.96, 2.76 |
| 20, 1 | 0.62, 0.70 | 0.32, 0.51 | 1.91, 2.77 |

A ragdoll held by a foot, a hand or its head, with nothing, 30 or 100 kg on another limb: no more than 0.04 rad past a limit at any time and 0.002 after ten seconds. The backend: up to 1.5, and 0.95. That is what limits are for in a game, so the long chains are no reason to wait.

**The guard** never worked for ragdolls held and loaded, limited chains, hung loads, or a ragdoll shot at with 0.05 to 10 kg at 300 to 900 m/s and hit by 1,500 kg at 30 and 90. In the 200 random worlds, run four times over, it worked 54 times. At six decades between masses it works often,
and does what it is for. What begins faster than 500 m/s keeps its speed, but five links that turn about each other as they fly at 600 m/s lose 2% of it in 2 s, and an engine adds nothing. The backend holds every body to 400 m/s, so no game loses by it. **PHYS-11** is to choose one limit for all bodies, on joints or not.

**Friction at limits.** An arm that lies level on its limit slides sideways when gravity is tilted by 30 degrees and stays at 25. On the backend it slides at 10. It lets go as soon as the limit is no longer pressed, and hinges have none. A limp limb on a slope may be seen to stick: **PHYS-11** looks at it with the brake.

**`LEFT`, over minutes.** Kept awake for five minutes, a beam with 5 times a box's mass does not move by 0.1 mm, chains with 100 and 1,000 times a link's stay within 0.04 mm, and limited chains creep by 0.2 mm. Nets of 9 and 36 loops with 100 knots' mass, for two minutes: 0.03 mm apart. No creep and no drift.

**Slack for what is off** (change 3) is what lets a weld down: the farther off, the more it gives, and over some load it runs away. The first version bore 100 times. Slack that begins only at 0.02 rad gives back most of that, but then two bodies whose joints contradict reach 480 m/s
for 88. The choice made is the right one of the two.

**Not tried in the first look:**

- **Frozen bodies**: `freeze_to_count` refuses a body with a joint. **Held bodies**: their joints rest for as long, as on the backend, and what hung on them falls. Let go, they come back at 3 m/s, where the backend throws them together at over 400.
- **`step_subset`** with half of a loaded chain listed, for a second: the others do not move, 5.5 mm apart at the worst and 0 after it. The backend: 35 mm and more.
- **Across a region's edge**: hanging, swinging and thrown over it at 30 m/s, as without regions to 0.01 mm apart.
- **Masses over 100 to 1**: all four tests of `joints_random.rs` with masses from 10 g to 100 kg and from 1 g to a tonne. All pass; one joint with limits gains 0.003% at the most.

### Not checked

`xtask ci`, clippy, debug builds, the suites of both crates (the implementer's word), the heap of ragdolls again, and drives with friction 0.5 but for that word.
