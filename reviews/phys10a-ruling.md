# PHYS-10's split and PHYS-10a: review and ruling (Decision Maker, 2026-12-25)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `8d57f647`.

| Commit | Ruling |
|---|---|
| `a20e0ba1`, PHYS-10 split into five packages | **Approved**, with the three edits to the plan below |
| `8d57f647`, PHYS-10a: solver kernel | **Not approved yet.** The design is right and it beats the backend's solver on stacks, but changes 1 to 6 come first |

Nothing calls the kernel, so none of the faults reaches a game today.

## The split

The cut is right: the solver alone on plain data, then the step, joints, speed, and subset steps with snapshots. The
dependencies hold, and PHYS-11, PHYS-13b and PHYS-53 now wait for the right parts. Everything in the old PHYS-10 has a place: the
`MPSN` section and `step_subset` (10e), SIMD, its bit identity and Miri (10d), the ragdoll pile (10c), and all five
points from PHYS-09c (10b). The edits, in the same pull request:

- **S1. PHYS-57's rule stays.** PHYS-10b says it "goes, if the solver's open gaps do its work". They do not: a gap is still
  measured to an endless plane. A 2 m box at 40 m/s, 10 cm above the highest edge of a row of slabs tilted by 0.05 rad,
  with contacts found 0.5 m ahead, touches nothing and is slowed to 11.3 m/s and thrown up at 8.5. It passes at 28 cm.
- **S2. Swept bodies between PHYS-10b and PHYS-11.** The backend's sweeps go with its step. PHYS-10b must say what a
  `Ccd::Swept` body does until PHYS-11, and name the tests that differ for it.
- **S3. Old references.** "PHYS-10" alone is still named as the owner of work in `physics.md` (build: PHYS-18's stress
  bench, PHYS-17's mass-property update, the `MPSN` section; module: PHYS-17, PHYS-09c) and in `vehicles.md` (VEH-08's
  physics share). Name the package. PHYS-17's update has none: give it to PHYS-10e.

PHYS-10b is large for an L. If pairs, islands and sleep are not running by its middle, split events, snapshots and regions off.

## PHYS-10a: what holds

Tried and found sound:

- **Mathematics.** The soft step, gaps from the bodies' motion, the friction cone and the implicit midpoint rule are right.
  `total` is the change of momentum to 5e-4 N s in 9,000, bounces included.
- **Determinism.** Fixed order, nothing kept between calls, only square roots. The golden is the same in debug and release.
- **Shapes and loads.** Planks of 10 m by 2 cm, sheets, rods, needles, 1 cm cubes, a loaded bridge, a plate on 196
  cubes, a box on 169 tiles. Light on heavy at any ratio.
- **Throws and friction.** 1,000 boxes thrown at up to 30 m/s with friction from 0 to 100: at most 0.3% gained in a tick.
- **Moving ground.** Lifts, see-saws and a press give no NaN and no throw. On a turntable a box creeps outwards, 8.7 cm in 10 s at
  1 rad/s and 1 m, as on the backend; at 3 m 36 cm, where the backend has 26.
- **Restitution.** Stacks and heaps at 0.5, 0.9 and 1 never exceed their first energy.
- **Odd input.** `dt` 0, 1e-9 and 1e-40, no inertia, and masses from 1e-8 to 1e12 kg stay finite.
- **A kilometre out.** Brick stacks rest. The tower leans 10.6 mm against 1.6.

## Required before merge

Changes 1 to 5 were tried here together; the trial is not in the tree. With six substeps and two passes the kernel's
own tests and the new ones all passed, but for the golden hash.

1. **The tower passes by a tuned number.** The test has one tower, exactly straight. Towers of 20 with each box up to 2 mm off to
   either side, the lean after 10 and 30 s:

   | Substeps x passes, `sag` | Towers | Awake at 10 s | Worst, 10 s | Median, 30 s | Worst, 30 s | Cost |
   |---|---|---|---|---|---|---|
   | 4 x 4, 0.03 (as built) | 60 | 13 | 32 mm | 14 mm | 118 mm | 12.4 ms |
   | 4 x 4, 0.04 | 60 | 1 | 11 mm | 3.0 mm | 7.0 mm | 12.6 ms |
   | **6 x 2, 0.03** | 24 | 0 | 3.4 mm | 1.3 mm | 3.1 mm | 12.2 ms |
   | 8 x 1, 0.03 | 24 | 0 | 1.7 mm | 0.7 mm | 1.8 mm | 12.7 ms |

   On the test's own tower the neighbours fail its 10 mm: `stiffness` 10 leans 12.6 mm and 30 161, `damping` 10
   13.5, `sag` 0.01 543 and 0.1 57, three passes 43, and six passes 14. More passes are the module spec's trap, "raising
   iteration counts to pass a stability test". The same time spent on substeps does more. **Six substeps and
   two passes** are to be the defaults; 8 x 1 left one brick stack of 200 rocking. The test gets 24 askew towers: all at rest at 10 s, none
   leaning by over 10 mm at 10 or 30 s. `stiffness`, `damping` and `sag` may stay.
2. **A body held to a plane has no friction.** With one axis locked and no turning out of the plane, one of friction's two
   directions cannot move, `det` in `Row::new` is 0, and so is all of `drag_mass`. A box at 3 m/s with friction 0.5 slides 9.0 m in
   3 s and does not slow, where theory stops it at 0.92 m; on a slope of 15 degrees it runs away. Where the determinant is lost against
   `k[0] * k[2]`, solve the direction that moves by itself. That gives 0.91 m. A mass of 1e20 kg, which
   `MassProps::Explicit` accepts, gives NaN in 60 ticks, as such products underflow. The trial did not mend that. It must stay finite, or be refused.
3. **A lasting force is taken for a knock.** `tally` drops the impulse of a point that met faster than `bounce_speed` in a
   substep. A steady push of over 1 m/s a substep does so every time, so the contact is never warm-started. Three boxes, the top one
   pressed:

   | Press, times its weight | Substeps | Top box, as built | With the rule off |
   |---|---|---|---|
   | 20 | 4 | stands | |
   | 30 | 4 | falls, 2.0 m | 5 mm down |
   | 100 | 4 | falls, 2.0 m | 17 mm down |
   | 13 | 2 | falls, 1.3 m | |

   What forces bring within a substep is not part of a knock. Two trials held the press, but at four substeps heaps then gained up to 0.3% of their
   energy in a tick, over the bar of 0.1%; at 6 x 2 one gained 0.04%. Test both: the press, and 32 heaps in place of 4.
4. **Spinning bodies gain energy when they hit.** Contacts use the inertia as it lay when the tick began, while the body turns by
   up to a radian or more in the tick. Sticks of 0.6 to 2 m let fall spinning, 100 a row, those that gained over 1% of their energy
   in one tick:

   | Friction | Spin, rad/s | As built | Worst | Inertia turned each substep |
   |---|---|---|---|---|
   | 0 | 50 | 7 | 11% | 0 |
   | 0 | 100 | 33 | 75% | 0 |
   | 0.5 | 100 | 1 | 5% | 0 |
   | 2 | 100 | 16 | 64 times | 0 |

   25 of 100 at 200 rad/s without friction ended with more than they began with. The backend gains a little in a tick more often, mostly under 6%
   and once 30%, but no stick ends with more than it began with. Turn the inertia, and
   what the rows make of it, with the body each substep, at least for bodies that turn far enough to matter. For all bodies it costs 0.9 to 1.4 ms of the bench.
5. **Fast spin blows up.** Newton's steps in `middle` do not converge for ever. A free slat of 2 cm by 20 cm by 2 m gains up to 1e9
   times its energy from 400 rad/s (40 of 200 axes), a block of 0.4 by 1 by 2 m from 700 (102 of 200), and at 10,000 one ended without a valid pose or speed. With fewer
   substeps it starts sooner. Contacts lead there: at 200 rad/s sticks on the floor reached 3e10 times. Scale the end's velocity to
   the start's energy, and fall back when the result is not finite: no gain at 10,000 rad/s, and the spin test still
   passes. Test it to there.
6. **The docs.**
   - "Dropped, 172 of 200 brick stacks rock" is not so for this code: none does, with 25,000 impulses dropped. It is the
     tower that needs them (54 mm sideways without) and the heavy box, which fails its 1 cm. With one pass the tower leans 50 cm, not 4.
   - `stiffness` says "at most a quarter of the substeps a second" and nothing holds it to that. Doing so helped little at 10 ticks a second and not at 4: correct the comment.
   - Module spec: "Solver" (one relaxing pass), the substeps under "Step pipeline", and the stack's bar under
     "Testing" (ruling 2). `progress.md` has no word of PHYS-10a.

Tests of 1 to 5 were handed over with this ruling, as `odd.rs` for `src/solve/tests/`. As built all fail but the heaps.

## Rulings

1. **Tuned numbers.** Only the tower's (change 1). No brick stack rocks for `stiffness` 5 to 15, `damping` 5 to 40 or `sag` 0.01 to 1, each
   changed alone. The heavy box's 1 cm is met by 6.6 mm and moves smoothly with `stiffness` and `sag` (14 mm at 10, 11 at 0.05). The other tests
   were run at five sets of substeps, passes and `sag`, and hold but for the angular momentum bar (ruling 2)
   and the one brick stack at 8 x 1.
2. **Bars.** A tower that sinks by under 2 cm: accepted. It is the boxes' own overlap under a load, 13 mm over 20 contacts, and
   grows with `sag` as theory says. Sideways stays at 1 cm. A pyramid of 91 for 100: accepted. "The settings' four substeps" becomes six,
   for no more time. The angular momentum bar, 1%, is met by 0.91% and exceeded at 6 x 2 without the other changes (0.96% with them): 1.5% is allowed, for
   a patch's arms are those of the tick's beginning.
3. **No Miri: accepted.** There is no `unsafe`. PHYS-10d's gate has it.
4. **Golden hash `ccf99290...`: approved as the first one**, the same in debug and release. The changes above will change it. The new one is
   recorded with the reason in the build spec and needs no third look if nothing but those changes made it.
5. **Cost: accepted now**, behind PHYS-10b's switch, and up to 14 ms after the changes. The same pile in the backend's whole step
   took 5.8 ms here with nothing asleep, not 3.6. PHYS-10d must win it back, and `physics.backend` does not change its default before.
6. **Status: stays `review`.** The second look reads `contact.rs`, `middle` and the new tests only.

## Not blocking

- **Mass ratios.** The heavy box sinks 6.6 mm at 100 to 1, 65 mm at 1,000 and through the light one at 10,000 (backend: 35 mm, through, through).
  Six boxes, light and heavy by turns at 100 to 1, lean 6 cm and four stay awake; on the backend they fall. The spec asks for 100.
- **Restitution 1 without friction.** Of 100 cubes let fall turned, 65 pass 102% of their energy within 20 s, at most 132%. On the backend
  49, at most 166%. A row of five boxes hit at the end does not pass the blow on as a cradle would.
- **Slow way out.** A box set 20 cm deep takes 82 ticks to come within 1 cm. `push_speed` hardly ever acts.
- **Rate.** At 30 ticks and four substeps a tower of 10 leans 3 cm; at 60 and two, 13 cm; at 60 and one, 1.4 m.

## For PHYS-10b

1. **Scale the impulses when the tick changes.** They are newton seconds a substep. A world that is not deterministic takes a `dt` of up to
   0.25 s. A tower of five at 1/60 and 1/30 s by turns leans 114 mm, and at 1/60 and 1/4 s it is thrown at 756 m/s. With the impulses, `drag` and `twist`
   times new over old substep length the first leans 0.3 mm, and the second falls but is not thrown. The same when `physics.substeps` changes.
2. **Substeps.** Six at 60 Hz and three at 128 (askew towers: 4.2 mm at worst; with two substeps and four passes 37). `physics.substeps` is live, 4
   by default, and says 128 Hz servers use 2. That stays right for the backend: the in-house step takes its own numbers behind the switch, and
   PHYS-11 changes the setting's default and help with the backend.
3. **Carry every impulse on**, as `World::touch` does, with `drag` and `twist`. Test it by the tower and the heavy box, not the bricks.
4. **PHYS-57's rule stays** (S1).
5. **Locks.** A velocity along a locked axis goes on: set it to 0. A body with any turning locked has no gyroscopic term.
6. **A patch that is not solved keeps its old `total`** (no points, or both bodies fixed). Clear it before impacts are read. `total` has no friction in it.
7. **Sleep.** Towers may creep for longer than the sleep time: the gate is that they sleep, not that they are slow at the end. Rest over 30 s as well as 10.
8. **Gates to add:** askew towers, the press, and spinning bodies that hit, through the world.

The review's tests were taken out of the tree. `xtask ci` was not run.
