# PHYS-72: the in-house step on one core

Decision Maker (`claude-opus-5-6`), 2026-12-27, read and run on `66547ca71`. A delegated ruling, not the owner's own. (M) measured here, in release on the cloud machine of four cores; (E) from the evidence handed in; (R) read.

**A. The change is approved with changes 1 to 3.** Change 1 mends a fault that it brought: a weight on a rope loses its speed, two thirds of it in five seconds. It was tried here and costs nothing.

**B. PHYS-72 closes with its miss written down. The bars stay as they are, and the default does not turn on these numbers.** One more package, PHYS-76, does what the profile did not show. PHYS-74 makes its evidence now and turns the default only after PHYS-76 and a ruling.

| Question | Ruling |
|---|---|
| A.1 A tree of joints by inverses | **Approved** |
| A.2 Joints worked out anew after 0.002 rad | **Approved with change 1** |
| A.3 to 7 | **Approved.** Read for the same bits; the finder's note needs a line (change 2) |
| B. Another bar | **Refused** |
| B. More work | **Yes, of two kinds, in a package of its own: PHYS-76** |
| B. PHYS-74 | Evidence now; **the switch waits** |

No second look is needed at A if the changes are made as written and `xtask ci --affected` passes, with the vehicles, which had not been run. The package may then be marked `done` by this ruling, once those it depends on are.

## A. Required before merge

### 1. What moves along a joint is seen in every substep

`Ties::look` goes on with the old pushes until a body has *turned* by 0.002 rad. On a rope, a slider, or any joint with a straight way that is not shut, the bodies also move apart: which way the rope lies, and the arm of a slider's pushes, change though nothing turns. A small weight about a post, no gravity, after five seconds (M):

| Rope, speed | As built | With the change | Worked out anew in every substep, as it was before | Backend |
|---|---|---|---|---|
| 0.3 m, 3 m/s | **0.98 m/s**, 5.6 mm over | 3.00, 0.5 mm | 3.00, 0.5 mm | 1.71, 0.3 mm |
| 1 m, 5 m/s | **2.85**, 4.9 mm | 5.00, 0.4 mm | 5.00, 0.4 mm | 4.06, 0.2 mm |
| 1 m, 20 m/s | **3.43**, 70 mm | 19.9, 6.2 mm | 19.9, 6.2 mm | 6.55, 3.4 mm |
| 3 m, 30 m/s | **9.85**, 59 mm | 30.0, 4.7 mm | 30.0, 4.7 mm | 17.1, 2.6 mm |

- `src/solve/joint.rs`, in `impl Joint`:

   ```rust
   /// Whether the two bodies may move apart some way, as on a rope or a slider. The arm of its pushes, and which way a rope
   /// lies, change then though neither body turns.
   pub fn may_part(&self) -> bool {
       self.locked[..3] != [true; 3]
   }
   ```
- `src/solve/ties.rs`, in `look`:

   ```rust
   let is_askew = self.rows.iter().any(|r| joints[r.joint()].may_part())
       || tied.any(|b| self.seen[b].dot(motions[b].turn).abs() < ASKEW);
   ```

   The doc of `ASKEW` gets: "Nor where a joint lets its bodies move apart, as a rope or a slider does: that changes what its pushes do though nothing turns."
- The test, at the end of `tests/limit.rs`. It fails without the change (M: 0.33 of its speed):

   ```rust
   /// A weight that goes round on a rope keeps its speed, and one on a slider keeps the turning of the two, though neither
   /// body turns.
   #[test]
   fn what_moves_along_a_joint_is_seen_in_every_substep() {
       let jobs = JobSystem::new(0);
       for (rope, speed) in [(0.3f32, 3.0f32), (1.0, 5.0), (1.0, 20.0), (3.0, 10.0)] {
           let mut w = world(0.0, None);
           let post = w.create_body(&BodyDesc::fixed(wp(0.0, 0.0, 0.0))).unwrap();
           let at = wp(0.0, -f64::from(rope), 0.0);
           let shape = ShapeRef::cuboid(Vec3::ONE * 0.05);
           let weight = thrown(&mut w, at, shape, Vec3::X * speed, Vec3::ZERO);
           let kind = JointKind::Distance { max: rope };
           w.create_joint(&JointDesc::new(post, Some(weight), kind))
               .unwrap();
           let mut far = 0.0f32;
           for _ in 0..300 {
               w.step(&jobs, DT);
               let at = w.body_pose(weight).unwrap().0;
               far = far.max(at.relative_to(wp(0.0, 0.0, 0.0)).length() - rope);
           }
           let kept = w.body_velocity(weight).unwrap().0.length() / speed;
           println!(
               "{rope} m at {speed} m/s: {} mm over, {kept} of its speed",
               far * 1e3
           );
           assert!(kept > 0.98 && kept < 1.001, "{kept} of its speed");
           let turn = speed / rope * DT as f32 / 6.0;
           assert!(far < rope * turn * turn * 2.5, "{far} m over");
       }
       let mut w = world(0.0, None);
       let shape = |half: f32| ShapeRef::cuboid(Vec3::ONE * half);
       let (still, spin) = (wp(0.0, 0.0, 0.0), Vec3::Z * 0.5);
       let carrier = thrown(&mut w, still, shape(0.5), Vec3::ZERO, spin);
       let above = wp(0.0, 2.0, 0.0);
       let slides = thrown(&mut w, above, shape(0.3), Vec3::X * 20.0, Vec3::ZERO);
       w.create_joint(&JointDesc {
           frame_a: Transform {
               translation: Vec3::Y * 2.0,
               ..Transform::IDENTITY
           },
           ..JointDesc::new(
               carrier,
               Some(slides),
               JointKind::Prismatic {
                   axis: Vec3::X,
                   limits: None,
               },
           )
       })
       .unwrap();
       let turning = |w: &PhysicsWorld| {
           [(carrier, 0.5f32), (slides, 0.3)]
               .map(|(b, half)| {
                   let mass = w.mass(b).unwrap();
                   let at = w.body_pose(b).unwrap().0.relative_to(still);
                   let (linear, angular) = w.body_velocity(b).unwrap();
                   (at.cross(linear) * mass + angular * (mass * half * half * 2.0 / 3.0)).z
               })
               .iter()
               .sum::<f32>()
       };
       let was = turning(&w);
       (0..60).for_each(|_| w.step(&jobs, DT));
       let off = turning(&w) / was - 1.0;
       println!("the slider's turning is off by {off}");
       assert!(off.abs() < 1e-4, "{off}");
   }
   ```

With it `limit`, `joints`, `d6`, `joints_random`, `determinism`, `energy` and `ragdoll` pass in-house (M). The city keeps its bits and its time (M: 12.7 and 12.9 ms for 12.7 and 12.7).

### 2. Why a side of a slab may be noted

`Pass::is_blocked` notes the answer only for `s == 0`. The comment says that it does not depend on the other shape, but not why the second is left out. Add: "Only for the first shape, whose frame is the pass's own: in the second's the same side comes out rounded otherwise from pair to pair, and which was asked first would decide."

### 3. Texts

- **Build spec, PHYS-72**: *As built*, the table of what was tried and taken back, the measured rows, and the gates as **missed** and closed by this ruling. Not "met but for". Status `review`.
- **Limits**, there: a body on a joint that goes round slower than 0.7 rad/s with nothing that slows it loses up to 8% of its energy in 10 s (M: at 0.3, 0.6 and 0.7 rad/s 4, 8 and 8%; none when worked out anew in every substep, 0.3 to 1.6% on the backend; at 1 rad/s none again). It is less than the brake takes from anything with a load.
- **Module spec, PHYS-11c, *Cost***: today's figures. And there and in `docs/guide/bodies.md`: "a heap of thousands can take twice as long to come to rest, and cost up to three times as much on one core over that time".
- `rapier` stays the guide's choice for one core, and "up to twice as slow" stays true for a step.
- **PHYS-74, PHYS-76, PHYS-67**: as section B has them.
- The **Reviewed** line with this file.

## A. What was looked at

- *The tree* (R). A push farther in is folded in by `lifts`, which is the first body's answer times the inverse, and the same list serves the way back because the matrix is its own mirror. What a pass pushes is kept in the link and written back at its end. Stops, friction and `spend` read none of it in between, or read it after. A spring that is spent is now solved against a speed and not for nothing, by a millionth, and `spend` puts it right in the same pass.
- *The inverse is as good as the factor*, for `LEFT` keeps the matrix within 10,000 of singular, and what rounding leaves is the next pass's (R).
- *`seen` and the factor are made as each tick begins*, so nothing new is carried from tick to tick, and `MPSN`'s number stays at 1: no field means anything else (R).
- *`STILL`* leaves out only products with nothing (R). It asks that the first body is fixed and at rest, so a lift that moves takes the whole way.
- *The sweep's early end* is the test that stood at its end, for the same faces and not for sensors (R).
- *The plane before the triangle*: a distance to a plane is never more than the distance to the triangle, and the rounding allowed is far over what 64 bits lose (R).
- *`is_slow`* bounds how far any point goes, so nothing is missed. It asks only a pair that was asked before, and what a snapshot keeps says which those are (R). For hulls and compounds the bound may be smaller than the one of `ahead`, so elsewhere than in the city and the heap bits may differ. That is no fault.
- *`takes`* gives what the long way gives when every point that pressed is still there (R).
- *Newton's third step*: two leave a few parts in a million of the turning under 30 rad/s, and the energy is set right after (R).

## B. Why no other bar

Medians of three runs of the benches at `66547ca71`, times the backend. The first three columns are the evidence's (E), the rest mine (M):

| | One core | Two | Four, ms | One core | Two | Four, ms |
|---|---|---|---|---|---|---|
| City with ragdolls | **1.69** | 0.99 | 6.23 | **1.64** | 0.95 | 6.50 |
| City without | 1.45 | 0.92 | 4.46 | not read | | |
| Heap of 1,000 | **1.84** | **1.27** | 1.40 | **1.88** | **1.36** | 1.47 |
| Heap of 4,000 | 1.31 | 0.95 | 11.51 | 1.30 | 0.95 | 11.78 |

The gate for four cores is met. Once the city has settled a step takes 12.9 ms for the backend's 7.8, 1.65 times, and 16.6 before the change (M, by turns).

The heap of 1,000 was 1.9 when the route ruling refused the switch, and is 1.84 to 1.88 now. A lower bar today would say only that it was hard. I looked for a better reason, that a heap which may never sleep is not what games have, and found the opposite. The same heaps let fall and left to sleep, 20 seconds, medians of three runs of one arrangement (M):

| | Backend, one core | In-house, one core | In-house, two |
|---|---|---|---|
| 1,000: the first two seconds | 101 ms | 235, 2.3 times | 171, 1.7 times |
| 1,000: all | 110 | 314, 2.9 times | 310, 2.8 times |
| 4,000: the first two seconds | 1,061 | 2,040, 1.9 times | 1,505, 1.4 times |
| 4,000: all | 5,415 | 16,053, 3.0 times | 11,516, 2.1 times |
| 4,000: the last step that is busy | 7.4 s | 14.0 s | 14.0 s |
| 1,000 asleep, a step | 0.008 ms | 0.06 | 0.12 |

So the benches flatter the in-house step: they time heaps that lie still, whose contacts are kept.

**What would not help** (M), so nobody tries it again:
- *Wider instructions.* The same code for AVX2 (`x86-64-v3`) gives the same bits and the same time within 2%; for AVX-512 (`v4`) it is 14 to 20% slower. Loads and spills are not what holds it up.
- *Fewer passes.* One pass over contacts for two, and two over joints for four: 3 to 5% in the city together, and the heap is slower.
- Five substeps, longer keeping and an earlier end for joints: the evidence's, 8, 2 to 6 and 2 to 3%, each with tests that fail or are near to it (E).

**What would.** "No single function is over 7%" is right and misleads. Counted by what is asked (M), the finder has 1,940 questions a step in the settled city and takes 4.0 ms for them. Balls, capsules and cylinders on the ground are 1,129 of them and 3.3 ms, a quarter of the whole step:

| | Questions a step | µs each |
|---|---|---|
| Cylinder on the pavement's slabs | 150 | 7.6 |
| Ball on the height field | 162 | 3.0 |
| Capsule on the height field | 242 | 2.9 |
| Capsule on the slabs | 247 | 2.7 |
| Ball on the slabs | 329 | 0.9 |

Where such a body lies over the inside of one flat face the answer is a formula. On slabs of 4 m that must be nearly always; on the field's triangles of 1 m less often for a capsule. I did not count it, so PHYS-76 begins with that. To bring the settled city to 1.5 times takes 1.2 ms, over a third of those 3.3.

## B. The packages

**PHYS-76, "Round bodies on flat ground, and heaps that come to rest"**, P5, M, depends on PHYS-72:
1. *Faces first.* A ball, capsule or cylinder against a triangle or the side of a box whose deepest points lie over the inside of that face is answered in closed form. The search of the closest points is for the rest. The kernel's reference tests stand with their tolerances; goldens that change are listed.
2. *Why a heap of 4,000 sleeps at 14 s for the backend's 7.4*, in parts and whole.
3. *What sleeps costs nothing*: 1,000 bodies asleep take at most 0.02 ms a step, with workers too.
4. *A new bench*, `bench_heap_rests`: the table above, both heaps, with one core, two and four, and the step in which the last sleeps.

*Gates*: PHYS-72's own, unchanged, in the same four scenes. Besides them, the heap of 4,000 sleeps within 1.25 times the backend's time, as the median of 8 arrangements, and the towers and stacks lean no more than now. `bench_heap_rests` is reported and has no bar.
*It is the last package for one core.* Each of 1 to 3 is worked on once. I expect it to bring the city under 1.5. I do not expect it of the heap of 1,000, of which half is solving and the rest is spread thin, and say so now.

**PHYS-74** depends on PHYS-11c and PHYS-76:
- The pictures, the brake, the friction of limits and handling may be made now, on PHYS-72's end, and are looked at again only where PHYS-76 changes bits.
- *The switch* needs PHYS-76's gates met. If any is missed, `rapier` stays the default, PHYS-74 closes with its evidence, and the in-house step stays the choice that it is. Whether steadier physics is worth up to twice the time on one core to every game that does not choose is then no question of measure. It is Ollie's, with the table above and the pictures before him.
- *A first look at the brake* (M): a weight that swings freely on an arm of 1 m has half its swing after 14 to 21 s, by how far it swings, and on the backend 95% or more after 30. Say in the evidence what the equation has for the brake, and what it does without.

**PHYS-67** no longer waits for PHYS-74. It depends on PHYS-11c, as its table says, and comes after PHYS-76, which works on the same step.

**PHYS-75** is as it was.

**Known and left** go to PHYS-76's scope as things to know, not as work: shares by the number of bodies, and an island with one joint that is never cut. Neither changes one core.

No game loses by this: `physics.backend: engine` is one line, and on four cores it is the faster of the two in three of the four scenes, and level in the heap of 1,000.

## Not run

`xtask ci`, clippy, rustdoc, debug builds, vehicles, rollback, `what_carries_a_load_on_joints_sleeps` and `ragdoll_pile_settles` (E), ARM and WebAssembly. The city without ragdolls was not read off in-house. The questions were counted, and the falling heaps timed, with clocks in the finder: with them the city took 13.7 ms a step for 12.9. Heaps that fall were one arrangement each.

The experiments were in a copy outside the repository that is gone. Its builds went to the repository's target directory, wrote over the release builds of `euc_physics`, of the crates under it and of nine of its tests, `prof` among them, and were taken out again. The next release build makes those anew. `/tmp/ab` was not touched.
