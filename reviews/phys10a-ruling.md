# PHYS-10's split and PHYS-10a: review and ruling (Decision Maker, 2026-12-25)

Delegated review under the owner's standing instruction, by `claude-opus-5-6`, read and run at `8d57f647`.

| Commit | Ruling |
|---|---|
| `3f40b55cc` (read as `a20e0ba1`), PHYS-10 split into five packages | **Approved**. Edits S1, S2 and S3 are in |
| `6bc730476` (read as `8d57f647`), PHYS-10a: solver kernel | Not approved alone; changes 1 to 6 were asked for |
| `ac5a44e20`, PHYS-10a: the review's changes | Not approved alone; changes 7 and 8 were asked for ([second look](#second-look)) |
| `0c6e71293`, PHYS-10a: round bodies roll | **Approved once change 9 is in** ([third look](#third-look)). Changes 7 and 8 are met but for what 9 names |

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

## Second look

Same day, by the same reviewer, at `ac5a44e20`. **Not to be merged as it is: a ball no longer rolls (change 7).** The
rest holds. No third look is needed if change 7 is made as below, its test passes and the golden hash stays `711f4e69...`.

### The changes asked for

| Change | Met | Seen here |
|---|---|---|
| S1, S2 | yes | |
| S3 | but for one line | PHYS-18's stress bench still says "PHYS-10 owns" (change 8) |
| 1, tower | yes | 24 askew towers: none awake, 3.4 mm at worst. 16 others: 2.9 mm |
| 2, held to a plane | yes | Also right on slopes that face any way to the plane: they hold, or slide as a body that may turn does. Masses to 1e33 kg stay finite |
| 3, press | yes | Let go after 100 times its weight, the top box rises 2.5 cm and settles |
| 4, spinning hits | for boxes | No stick gains 1% in a tick up to 500 rad/s, and at 2,000 at most 1.7%. Round bodies got worse: change 7 |
| 5, fast spin | yes | Energy kept to 0.05% and momentum to 0.07% at 50 to 400 rad/s |
| 6, docs | but for two lines | Change 8 |

All 20 of the kernel's tests pass. The bench takes 12.1 ms.

### Required before merge

**7. Round bodies do not roll.** `Row::turn` turns the arms with the body. That is right for a corner, which stays where it is on the
body. Where a ball touches does not: the place under its centre is always the lowest. The turned arm lies behind the centre, the push there
brakes the spin, and `look`, which turned the arms before too, takes the gap to open while the ball sinks. Rolled on a level floor
without slipping, friction 0.5, after 5 s:

| Ball | Speed | Before (`6bc730476`'s way, at six substeps) | As it is now | The backend | With the change below |
|---|---|---|---|---|---|
| r 0.5 m | 2 m/s | 2.00, sinks 0.8 mm | **1.51, 19 mm** | 1.86, 0.6 mm | 2.000, 0.03 mm |
| r 0.5 m | 10 m/s | 9.96, 13 mm | **2.11, 287 mm** | 9.29, 7 mm | 10.000, 0.02 mm |
| r 0.5 m | 30 m/s | 29.5, 50 mm | **9.8, 516 mm** | 22.0, 11 mm | 30.000, 0.01 mm |
| r 0.1 m | 10 m/s | 9.41, 34 mm | **0.51, 167 mm** | 4.21, 7 mm | 10.000, 0.01 mm |
| r 0.02 m | 5 m/s | 3.74, 19 mm | **0.11, 39 mm** | 0.80, 2 mm | 5.000, 0.01 mm |

Cylinders on their side do the same. Balls thrown spinning at 100 rad/s go 0.6 m into the floor, and with friction 2 eight of 60 gain over 0.1%
in a tick. The sinking of the "before" column was there at the first look, which tried boxes only and missed it.

The change, tried here: a `Point` says how round each body is there, `round: [f32; 2]`, the radius about a core point that does turn
with the body. It is the radius for a ball or a capsule, the cylinder's radius on its side, and 0 for corners, edges, faces and rims. With `n` from the first to the second:
- `Row::new` keeps the arms of the core points, `arm_a - n * round[0]` and `arm_b + n * round[1]`, and works `apart` out from those;
- `look` stays as it is;
- `turn` makes a lever's arm by turning the core's and adding the radius again, `+ n * round[0]` and `- n * round[1]`. The middle of the patch the same, with its points' radius.

With it the balls gain nothing over 0.04% in a tick and sink 1.9 mm at most as they land. With `round` 0 nothing changes, so the golden hash stays. Keeping the arms still
and turning only the inertia is not enough: it gives the "before" column back.

Test: balls and cylinders on their side of 0.5, 0.1 and 0.02 m, at 2 to 30 m/s for 5 s, keep their speed to 0.1% and sink under 0.1 mm; balls thrown spinning at 100 rad/s
gain under 0.1% in a tick and sink under 5 mm. Capsules were not tried here: add one. PHYS-10b fills `round` in from the shapes, and its spec says so.

**8. Three lines of the docs**, in the build spec:
- PHYS-18's "Still open": listed islands are PHYS-10e's, not PHYS-10's (S3).
- "Over 128 heaps 0.5 to 0.75 keep the most gained in a tick under 0.08% and all asleep; at 1 it was 0.33%" is the luck of those heaps. See the table below: say that up to one heap in a hundred gains
  0.1 to 0.3% in one tick, at any number from 0.2 to 1.
- "Angular momentum (to 1.5%)": the test holds it to 1%. Say 1%.

### Rulings

1. **`knock_speed` is not a tuned number.** 300 new heaps of 40 for each value, energy gained in one tick:

   | `knock_speed` | 0.1 | 0.2 | 0.3 | 0.4 | 0.6 | 1.0 |
   |---|---|---|---|---|---|---|
   | Heaps over 0.1% | 0 | 1 | 1 | 0 | 2 | 2 |
   | Most | 0.04% | 0.28% | 0.11% | 0.07% | 0.28% | 0.13% |
   | Heaps awake | 5 | 2 | 1 | 1 | 0 | 3 |

   Askew towers (2.0 mm) and the press are the same from 0.1 to 1.5. At 0 one of six towers falls and so does the pressed stack, and with no rule at all a heap gained 0.4%. So the rule is needed and its number hardly matters.
   0.6 may stay.
2. **`many_heaps_gain_nothing` passes by its seeds**, not by the number: 5 of 500 other heaps are over its bar at 0.6. It may stay as it is. When a later change of bits trips it, the bar becomes "at most
   one of the 32 over 0.1%, none over 0.5%", and `knock_speed` is not moved to pass it.
3. **`drag_mass`: accepted.** Shares keep the products in range, and with one way to slide the fallback is the exact inverse. It takes a body for held where one way is 100,000 times as hard to move as the other; no solid shape comes near that.
4. **0.02 radians: accepted.** `end`: accepted; at speeds where Newton's steps do converge the scale is 1 but for rounding.
5. **Golden hash `711f4e69...`: approved**, the same in debug and release. Everything in the diff that moves bits belongs to changes 1 to 5.

### Not blocking

- Of 1,000 other brick stacks 3 are still awake after 10 s at 6 x 2, 1 at 4 x 4, 1 at 8 x 2 and none at 6 x 3. The backend leaves about half.
- **For PHYS-10b:** two bodies of 1e36 kg on each other overflow, and `clamp` in `rub` then panics on the NaN, in release too. A mass that `MassProps::Explicit` accepts must not stop the
  server: refuse one over 1e30 kg, and let no velocity that is not finite reach the kernel.

The experiments were taken out of the tree. `xtask ci` was not run.

## Third look

Same day, by the same reviewer, at `0c6e71293`. **The departure is not needed: the cause of the steering was found, and with it mended half
the gap is taken in everywhere.** Merge once change 9 is in. No fourth look is needed if its tests pass and the golden hash stays `711f4e69...`.

### The departure

It was right that `place` is halfway between the surfaces and that the core arms of change 7 as written were off by half the gap; that was this
review's mistake. Taking the half in only where the gap is open is safe behind no caller, but it hides the cause and is not said
honestly enough: the code comment gives the off-axis point as what keeps a cylinder on its line, and neither it nor "As built" says that this was found by trial with the cause unknown.

**Why cylinders steer.** The twist row holds the turning about the normal at zero. A cylinder whose one end is pressed in deeper lies with its axis
tilted by a small angle, so the spin about its axis has a part along the normal, which the row takes away. What is left is no longer about the axis,
and the axis swings round at the spin times the tilt. The swing presses the deeper end harder, which feeds the tilt. With the half taken in everywhere:

| Cylinder, r 0.1 m | Ends pressed in | Spin times tilt | Seen |
|---|---|---|---|
| 300 rad/s | 0.22 mm and none | 0.17 rad/s | 0.155 rad/s |
| 100 rad/s, last second | 1.7 mm and none | 0.43 rad/s | 0.42 rad/s |

The off-axis point only kept the overlap, and so the tilt, small. At 500 rad/s the tilt was back and so was the steering.

**A second fault, in the same lines.** The friction's middle does not take the gap in at all, and the levers of a tick's first substep are taken from `place`, not from the surface. A
ball of 0.1 m that lands at about 8 m/s spinning at 100 rad/s, friction 2, must leave rolling at 2/7 of its rim's speed. It left between 18% too slow and 5% too fast.

### Changes 7 and 8

8 is met. 7 is met but for two things in `round_bodies_roll`: it leaves out 0.02 m at 10 and 30 m/s, and it looks at the speed along the line only, so
steering of up to 2.5 degrees passes. Both go into change 9.

### Required before merge

**9. Take the gap in everywhere, and twist about what is square to the line of contact.** In `contact.rs`, for round bodies only; with `round` 0 no bit changes:
- the core arms take in `round + gap / 2` whatever the gap's sign, for the points and for the middle, whose gap is weighted as its place is;
- in `Row::new` the levers of `push` and `across` are the core arms with `round` added back, as in `turn`, not `place`;
- where a patch has two points and a body in it is round, `about` is not `n` but `n - line * line.dot(n)` made a unit, `line` being the unit direction between that body's two core points, as they are turned now. In `Row::new` and in `turn`;
- the comment on `half`, the test's comment and the "As built" sentence on 400 rad/s go. "As built" says the above in two lines, and the list of tests says 1,500 rad/s, not 300.

Tests: `round_bodies_roll` without its limit on speed, and with the speed across the line under 0.1% too; and a new one, the ball above dropped from 40 heights 4 mm apart with contacts found
0.15, 0.2 and 0.5 m ahead, which ends within 0.1% of 2/7.

Tried here: all of the kernel's tests pass with the golden hash as it was. Balls, cylinders and capsules keep their speed to 0.01% and their line to under 0.1% up to 1,500 rad/s, and sink 0.06 mm at most. All 120
landings are within 0.1%.

### For PHYS-10b's gates

- The two tests above on the new step, with contacts and `round` from the real shapes, not the tests' `Form::round`, and with the round body as the first of the pair and as the second.
- A cylinder that tips from its rim on to its side and back, and one rolling with a tilt about the angle at which `round` goes from the radius to 0 (0.01 in the tests): no gain over 0.1% in a tick and no jump in height over 1 mm.
- Balls and cylinders rolling over the seams of tiles and of a mesh, and on each other: these were not tried here.
- A thin disc on its edge (r 0.1 m, 4 cm wide) at 1,000 rad/s still steered 1 to 2 degrees in 5 s, in a trial with only part of change 9. State what it does; it does not block.

The experiments were taken out of the tree. `xtask ci` was not run.

*Implementer's note:* change 9 is in as tried, with both tests. All 23 kernel tests pass and the golden hash is unchanged.
