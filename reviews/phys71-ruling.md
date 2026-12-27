# PHYS-71: vehicles on the in-house step, and the tests that differ

Decision Maker (Opus 5.6), 2026-12-26, read and tested on the uncommitted change on `778bdd9ff`. A delegated ruling, not the owner's. (M) measured here in release, (R) read.

**Approved with changes 1 to 6.** Change 1 is to the solver: its code is below, tried here. No second look is needed if it goes in as written and the changed `d6` test holds.

| Question | Ruling |
|---|---|
| 1. `substeps_in_tick` | **Accepted.** The hull and the planner were the only two that took `physics.substeps` for the step's own (R). The boat creeps 6.2 mm in-house (M). It needs a test that the gate runs (change 5) |
| 1. A limit's spring counts its arm | **Right to count it, and constant is right.** The formula is right only for an arm that lies square to the axis or along it. For others it is far off (change 1) |
| 1. `Ties::brace` | **Accepted.** Without it `an_arm_counts_in_how_an_end_gives` fails, 61 mrad for 53 (M) |
| 2. Eight bounds | **Accepted**: six as they are, `net_roundtrip_drift` and `a_landing_survives_rounding` once they are narrower (changes 2 and 3). The plank's test needs one bound more (change 4) |
| 3. Documents | One cause is wrong, and some numbers and lines (changes 2 and 6) |

## The arm (M)

How far a body goes past a limit of 2 Hz that it meets at 1 rad/s, for how far it should. 0.97 is right; the rest is the size of a substep. All about z, the two other turning ways locked.

| Case | Now | With change 1 |
|---|---|---|
| Against the world, 10 kg, inertia 1, 1 m out | 0.97 | 0.97 |
| The same, and 0.5, 1 or 2 m along the axis | 1.66, 2.37, 2.93 | 0.97 |
| A door of 20 kg on a hinge 0.45 m out and 0.8 m up | 1.67 | 0.97 |
| Two alike that fold up together, or lie on one side | 0.97 | 0.97 |
| Two alike, their arms at a right angle: 0.5 m, inertia 1; 1 m, inertia 0.1 | 1.17, 4.98 | 0.97 |

There are two causes. The locked turning ways are not taken out, though they stop the body from giving in them. And `gives` takes both arms to be square to the push that holds the point, which they are not where they lie at an angle to each other.
A hinge at the corner of a door is what most games have, so this is not a rare case.

## The bounds

| Test | Ruling |
|---|---|
| `seam_property_ballistic` | The test's assumption was wrong. The in-house step is 3.1 mm from the `f64` place for a bound of 6. At full size, 3.1 for 6 and 25 for 45 (M). Speeds and regions are still held to the bit |
| `impacts_on_a_ridge_tell_what_was_given` | The count only shows that the test sees enough. What matters, none too much, is unchanged. It is 844 now, and 1,500 on the backend (M) |
| `a_heap_of_every_shape_settles` | The last dumb-bell sleeps after 16 s (M). No energy is gained; it rocks |
| `pieces_fly_over_a_region_edge` | A stack of three is rest. That all sleep is still asked |
| `a_car_with_a_burst_tyre` | 16.9% and 20.9%, each held to 2 points (M). Nearer to what the numbers say, not farther |
| `a_parked_vehicle_rides_along` | 59 mm in-house, 46 on the backend (M). Widening it on both is right: the backend's 46 for 50 was luck of the start. Not rounded, both still hold 20 mm |
| `net_roundtrip_drift` | Accepted, but not for the reason given (change 2) |
| `a_landing_survives_rounding` | The reason is right: one wheel touches a tick sooner or not, and the two part from there (M). Over 280 landings from 0.25 to 1.2 m, six on the in-house step and two on the backend's go over 0.5 degrees, and the worst are 3.6 and 3.7. So the backend does it too, less often. 2.0 is what this test's heights need, not a bound on all landings (change 3) |

**What parts the SUV** (M). It is no slide. At tick 137 the automatic gearbox of one shifts up to third and that of the other stays in second, while they are 0.2 to 0.5 mm apart. From then on they pull with different gears.
Of the starts 90 to 103 all but one drift by over 10 mm, and of 104 to 129 none by over 8: they are one event. It ends 79 mm off from 100, and 110 from 103. A client that predicts gets the server's gear with its next state, so this is accepted.

## Required before merge

1. **Count the arm whichever way it lies.** `solve/joint.rs`, `Joint::lightness`: put this in place of all from "How far a twist that turns them apart" to the end of the loop. `d6`, `joints_random`, `energy` and `ragdoll_drive` pass with it (M). Tidy it for clippy as needed, without a change to what it works out.

   ```rust
   // What a unit push in each way does in every other, of which those that are shut are then taken out.
   let slips = a * turn_a + b * turn_b;
   let gives = moves + a.dot(a) * turn_a + b.dot(b) * turn_b;
   let mut does = [[0.0f32; WAYS]; WAYS];
   for i in 0..3 {
       let (along, across) = (axis(i), slips.cross(axis(i)));
       for j in 0..3 {
           let on = axis(j);
           does[i][j] = gives * along.dot(on)
               - a.dot(along) * a.dot(on) * turn_a
               - b.dot(along) * b.dot(on) * turn_b;
           does[3 + j][i] = across.dot(on);
           does[i][3 + j] = across.dot(on);
       }
       does[3 + i][3 + i] = turns;
   }
   for shut in (0..WAYS).filter(|way| self.locked[*way]) {
       let row = does[shut];
       let by = inverse(row[shut]);
       for other in &mut does {
           let less = other[shut] * by;
           for (x, of) in other.iter_mut().zip(row) {
               *x -= less * of;
           }
       }
   }
   for way in 3..WAYS {
       light[way] = does[way][way].max(0.0);
   }
   ```

   Add to `an_arm_counts_in_how_an_end_gives`, at the same 4%: a hinge against the world with the arm (1, 0, 1), and two bodies of 10 kg and inertia 0.1 with the arms (1, 0, 0) and (0, 1, 0). Say in **Built** and in `stiffness_hz`'s doc that the locked turning ways count.
2. **`net_roundtrip_drift`: the true cause, and only that.** A start may be over 50 mm or 0.5 degrees only where the two end in different gears; assert it. Keep "at most one", 0.1 m and 1 degree. Correct the test's comment and the table in `build/simulation/physics.md`: a gearbox that shifts in one and not in the other, not the edge of a slide; and the one of 602 stands for 13 starts between 90 and 103, up to 110 mm.
3. **`a_landing_survives_rounding`: 2.0 degrees for the gravity cart only.** All others keep 0.5 on both steps; the worst of them in-house, over all 280, is 0.49, and 60 mm at a height that the test does not have (M). Write the counts above in the table, so that nobody takes 2.0 for the most that can happen.
4. **`a_light_plank_on_what_moves_carries_a_car`: bound the squat.** The test now looks away from 1 to 5.5 s after the ground starts to rise, and a car that fell through the plank and came back would pass. Assert that it is never over 0.15 m off from tick 120 on. It is 130 mm at the most, and back within 10 mm 4.0 s after the speed is gathered (M).
5. **Test `substeps_in_tick`.** The boat and the seams see the in-house number only when the environment asks for that step, and the gate does not. Assert: `physics.substeps` on the backend's step and with in-house detection alone; 6 at 60 Hz and 3 at 128 Hz on the in-house step.
6. **Text.**
   - `modules/simulation/physics.md`, PHYS-71: "holds the car within 10 mm" is true at rest and at a steady speed. Add that while the ground gathers 3 m/s in a second the car sinks 130 mm and needs 4 s to come up. Put the 130 mm in **Built** and in `build/simulation/vehicles.md`'s open point too; 50 kg sinks 88 mm on the same step and needs 0.4 s (M).
   - `build/simulation/physics.md`, table: the ridge's ticks are 844, not 841. The heap's test runs 17 s where it ran 15, not 10; it sleeps after 16.
   - `build/simulation/vehicles.md`, VEH-16, **Tests**: "and one that waits for PHYS-11" is no longer true.

## Limits accepted, for the docs

- *The arm counts as it does with the two frames in line*, not as the joint is bent where its limit is. For two like bars of 10 kg, inertia 1, held 0.5 m out, a limit near half a turn has 3.5 times the inertia that it is reckoned with, and swings 1.9 times slower (R). A constant stiffness is worth that. Who wants another puts the frames in line where the limit is.
- *A landing or a shift can go either way on rounded state*, on both steps, and then up to 4 degrees or 11 cm in a second. The next state from the server puts it right.

## For later packages

- PHYS-11c: whether players see the cart's landings or the SUV's shift when the server's state comes in. Both are more frequent in-house. It judges by the feel; nothing here did.
- Vehicles: the gearbox decides on a bare threshold, so half a millimetre decides a gear. A band about it would be better, on either step. File it if a game shows it.
- PHYS-69 keeps the two `beside` tests. Nothing else of PHYS-10b's table is open.

## Optional

- `a_heap_of_every_shape_settles` asks who sleeps at one tick, and a cylinder that still rolls can wake a box: at 20 s one has (M). Ask instead that each has slept once.

## Notes

- Not run here: `xtask ci`, clippy, `check-plan`, debug builds, whole suites, any of `euc_gameplay_net`. The claims that all other tests pass on both steps are taken from the author. The gate that merges is still `cargo run -p xtask -- ci --affected --test-jobs 4`.
- Sources patched to try things were put back; the diff of `engine/crates/simulation` is the same as before.
