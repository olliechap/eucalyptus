# PHYS-70: what sweeps left

Decision Maker (Opus 5.6), 2026-12-26, read and tested on the uncommitted change on `c10939a77`. A delegated ruling, not the owner's. (M) measured here in release, (R) read.

**Approved with changes 1 to 5.** Changes 1 and 2 are to the sweeps: their code is below, tried here. As it stands the change makes long round bodies go into walls more often than before it, so it does not merge without them. No second look is needed if they go in as written and the tests of change 3 hold.

| Question | Ruling |
|---|---|
| 1. `Piece::reach` | The bound on the motion is right. How it treats a near start, a late overlap and the end of its steps is not (change 1) |
| 1. `touch`, the lists, `merge`, `impact_pairs`, the kept collector | **Accepted**, no fault found |
| 2. The tree's allocations | **Accepted until the tree goes**, but it is up to five in a step, not one or two (change 5) |
| 3. "Chance, not PHYS-57's rule" | **Not accepted as the reason.** It is not the rule, but it has a cause that can be mended (change 2). What is left after that is accepted |
| 4. Up through a height field | **Wanted.** The text says too much of what comes back (change 5) |
| 5. Documents | Changes 4 and 5 |

## The code

- *The bound* (R). The middle goes along a line, and the turn is a normalised chord, which is fastest half way, at four times the tangent of a quarter of the angle. The gap along a fixed direction closes no faster than `moves.dot(into) + turns`, so a direction in which nothing closes is rightly the end of the search.
- *A near start.* A round piece that begins within 1 mm of a wall is told to touch it from the start, and is then not swept. A body that a contact has just stopped lies there, so its other end swings through. The old search went on to the touch itself.
- *A late overlap.* On a wall 120 m wide GJK says up to 14 mm of air where there is none, or an overlap where there was air (M). `reach` then says "overlaps from the start", in the middle of the tick, and the hit is lost.
- *The end of the steps.* 64 are not enough for a long body that spins near a wall: beside 23,948 searches that met something 4,473 ran out, and 780 of those would have met it too (M). That too is taken for no hit.
- *Sensors* need the last case left as it is: a body that only came near must not be told of. Otherwise `reach` does right by them (R).
- *`touch`* is the backend's `contact` line by line, and the EPA empties itself at each call (R).
- *Lists and `merge`* (R). Lists are cleared when they are taken, so only their memory is used again. Keys are unique once the known and the double are out, so an unstable sort has one result. The blanks are always as many as are still to come.
- *`impact_pairs`* is sorted and without doubles at each of the two places that write it, in the order that the set had (R).
- *The collector* is emptied on every way (R): a full step and a subset's go through `collect_events`, which drains both lists whatever it skips; a region's `take` drains both; the early return in `advance_in_house` gives back one that is empty.

## How often a body goes through a wall with one end (M)

A wall of 2 cm, 2,000 bodies of each kind thrown at it at 3 to 250 m/s, turning at 0 to 100 rad/s, 60 ticks. How many times one that was less deep comes out at the far side with its end. Walls of tiles 5 m wide, and one wall of 120 m.

| | Backend | Before PHYS-70 | As it stands | With change 1 | With 1 and 2 |
|---|---|---|---|---|---|
| Round rod, 2 m by 6 cm | 303, 333 | 494, 507 | 758, 800 | 116, 128 | 115, 129 |
| Round rod, 4 m by 10 cm | 494, 492 | 537, 530 | 765, 726 | 240, 175 | 237, 175 |
| Disc, 80 by 4 cm | 511, 541 | 290, 394 | 388, 412 | 92, 94 | not run |
| Can, 40 by 40 cm | 256, 256 | 81, 97 | 107, 116 | 30, 36 | not run |
| Square rod, 2 m by 6 cm | 483, 456 | as it stands | 824, 814 | 824, 814 | 76, 77 |
| Square rod, 4 m by 10 cm | 617, 560 | as it stands | 727, 730 | 727, 730 | 130, 105 |

No rod's middle went through the one wall as it stands or with the changes, nor the tiles with them. Fewer ends go in than on the backend, but a round rod that is in stays longer: over 2 cm deep for 1,863 body-ticks for the backend's 1,290 on tiles.

## The deeper ticks (M)

PHYS-57's harness with 200 seeds each, 10 to 250 m/s, joined and not, boxes and a mesh: 5,760,000 body-ticks.

| | Deeper by over 1 cm with the rule | Less deep | Over 2 cm deep, with it and without | Through |
|---|---|---|---|---|
| As it stands | 9, up to 16 cm | 8 | 36,668 and 36,666 | 0 |
| With changes 1 and 2 | 1, 10 cm | 0 | 3,104 and 3,103 | 0 |
| Backend | 212 | 172 | 87,505 and 87,519 | 7,368 |

So the author is right that the rule is not to blame. But the long body that touches one wall and goes into it with its other end is the near start again, in the sweep by points: it stops within 1 mm and counts as touching. Mended, twelve times fewer bodies end deep.
A1 allowed none at the switch. **The one of 5.76 million is accepted**: it is over 90 m/s, no middle passes, and there are none in the harness's own 302,400. This closes the point for PHYS-11c.

## Required before merge

1. **`reach`: a near start, a late overlap, the end of the steps.** `world/step/sweep.rs`. Add `is_sensor: bool` as its last argument, and `const TOUCH: f32 = 1e-5;`, no farther off than which a piece touches. From `let mut at = 0.0;` to the end:

   ```rust
   let (mut at, mut near) = (0.0, slop);
   // The last place where the two were apart, where it is safe to put the piece.
   let mut last = None;
   for _ in 0..STEPS {
       let there = pose.inv_mul(&self.sweep.transform_at(at));
       let mut simplex = VoronoiSimplex::new();
       simplex.reset(CsoPoint::from_shapes(&there, a, b, toward(&there)));
       let found = gjk::closest_points(&there, a, b, f32::MAX, true, &mut simplex);
       let GJKResult::ClosestPoints(on_part, on_piece, out) = found else {
           return Some(last.map_or((at, None), |(at, met)| (at, Some(met))));
       };
       let gap = (on_piece - on_part).dot(out);
       let into = pose.rotation * -out;
       if at == 0.0 {
           near = slop.min(0.5 * gap).max(TOUCH);
       }
       let point = *pose * on_part;
       let met = Touch { point, into, gap };
       if gap <= near {
           return Some((at, Some(met)));
       }
       last = Some((at, met));
       // Within half of `near` there would be no end to it.
       let closes = moves.dot(into) + turns;
       at += (gap - 0.5 * near) / closes.max(f32::MIN_POSITIVE);
       if at >= most {
           return None;
       }
   }
   last.filter(|_| !is_sensor).map(|(at, met)| (at, Some(met)))
   ```

   A body put back there that would have met nothing is not harmed: `cast_at` puts back only what ends the tick deep in the part.
2. **The sweep by points: the same near start.** In `cast_at`, move `let went = ...` up to before the sweep. Where the sweep by points gives a hit with `hit.fraction * went <= NO_WAY` and it is no sensor, go on to `piece.reach` in place of that hit. `Separated` still returns `None`.
   With that alone a loaded box at 60 m/s is held up on tiles, 112 m of 120: it lies 5 mm deep by its load, and the next tile is met from the side again and again (M). So what a load had pressed in as the tick began must not count. Split `is_before`:

   ```rust
   fn is_before(&self, pose: &Pose, point: Vector, into: Vector) -> bool {
       self.behind(pose, point, into) <= IN.min(IN_SHARE * self.thin)
   }

   /// How far at `pose` it is behind a plane.
   fn behind(&self, pose: &Pose, point: Vector, into: Vector) -> f32 {
       let shape = self.shape.as_support_map();
       shape.map_or(f32::MAX, |s| (s.support_point(pose, into) - point).dot(into))
   }
   ```

   and in `is_stopped`, where there is no face:

   ```rust
   let is_near = c.into.dot(into) > FACING;
   // What a load had pressed in as the tick began is the contacts' to push out.
   let most = IN.min(IN_SHARE * piece.thin);
   let was = piece.behind(&start, c.point, c.into);
   c.gap >= -most - was.clamp(0.0, most) && (is_near || was <= 2.0 * most)
   ```

   Both changes may be tidied for clippy, without a change to what they work out. With both, on the in-house step, `sweep`, `step`, `unreached`, `energy`, `d6`, `ragdoll`, `seams`, `replay`, `snapshots` and `detection_alloc` and `joints_random` pass, `beside` fails only PHYS-69's two (9 boxes sink in tiles where 12 did), `detection` and `regions` fail only the two tests about the backend itself, and `wheels`, `assists`, `damage`, `cornering`, `hull`, `rest`, `net` and `ground` of the vehicles pass (M). `bench_fast_boxes` costs the same (M).
3. **Tests.**
   - `sweep.rs`: round and square rods, 2 m by 6 cm, thrown as in the table above at one wall of 2 cm. No middle goes through, and of 2,000 of each no more than 200 times does an end come out at the far side. Neither the change as it stands nor what was before it passes this.
   - `unreached.rs`, `a_body_turned_aside_within_a_tick_is_hardly_ever_deeper`: on the in-house step ask for none deeper by over 1 cm and none through. It allows 12 in 100,000 there now, which would hide a step back.
   - `sweep.rs`: a round body that spins past a sensor and comes within a centimetre of it, but does not meet it, is not told of.
4. **Run again and write down what changes 1 and 2 move.** Every vehicle program not named above, the 61,440 thrown bodies and the wedges of PHYS-11a's **Numbers**, and `detection_alloc`'s table, where box and hull are now 391.
5. **Text.** `build/simulation/physics.md`, PHYS-70, and the module's spec.
   - *The tree's allocations.* Its list of new pairs is made anew and grows by doubling, so a step in which 40 pairs come allocates five times, and more with more pairs (M). Not "once or twice". "A warm step allocates nothing" is true of a world without kinematic bodies: `advance` makes a list of those in every step, on both steps (R). Say so.
   - *The deeper tick.* Replace "is chance" with the cause and the numbers above.
   - *Under a height field.* "One that has got below, by a restore, a spawn or a hard blow, comes back" is not so. A box that lies half under the ground, or wholly, and has no speed upwards falls for ever, on both steps; at 3 m/s in-house it comes out from 0.3 m down, and from 0.6 m it does not get there (M). Write: a body that goes up comes out, nothing lifts one that does not, and a game puts back what it finds below. Nor does the backend "keep" bodies below; it turns them back and they fall.
   - *Say it where a game's author looks*: a line at `ShapeRef::HeightField` that it is ground, solid below and met from above only, and that a ceiling is a mesh. On the default step it still stops most from below, so name the step.
   - *A round piece* is swept by the gap also where the round one is what is met, as a box at a pillar. Say "where either is a cylinder".
   - `modules/simulation/physics.md` has no word of PHYS-70. Add its line to **Implementation status**, and to the module's row in the matrix if that changes.

## Reasons, 2 and 4

- *The tree.* The list is the backend's own local one and cannot be kept from outside. It comes only with new pairs, the backend's step does the same and more, and the tree goes with the backend. The budget of none in a steady step holds, as no pair comes there. If the tree is still there when the default turns, PHYS-11c lists it among what a person accepts.
- *Height fields.* `reviews/exact-sweeps-midphase-ruling.md`, B1, has them solid below, and the contacts are so. To stop a body from below would press it into the ground that it is to leave. Terrain has no underside that a player should see.

## For later packages

- PHYS-11c: nothing of the deeper ticks is left to judge. Long bodies still end astride of a thin wall, up to 12 in 100 throws at 2 cm, and may stay so for many ticks, for their middle is held on its side.
- PHYS-69 keeps the two `beside` tests; its numbers are to be taken with changes 1 and 2 in.
- When GJK is the engine's own: its error on shapes over 100 m wide, up to 14 mm here.

## Notes

- Not run here: `xtask ci`, clippy, `check-plan`, debug builds, whole suites, and any difference between numbers of workers with changes 1 and 2 but for `sweeps_are_the_same_every_time`, which passes. The claims for all other tests are the author's.
- The gate that merges is still `cargo run -p xtask -- ci --affected --test-jobs 4`.
- Sources and tests patched to try things were put back; the diff is the same as before, by its hash.
