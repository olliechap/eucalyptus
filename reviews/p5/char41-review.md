# CHAR-41 review: garments driven by animation (2026-12-27)

Decision Maker (delegated by the project owner). Read: commit `1bbe5c07` on `char41`, against the CHAR-41
section of `docs/game-engine/build/rendering/character-rendering.md` and `reviews/p5/char41-44-ruling.md`,
D2 to D8; and the twelve strips in `/tmp/cape`. I read code and pictures only: I built and ran nothing.

**Ruling: the code is accepted, with fixes C1 to C4. The look is refused for now, because the pictures do not
show enough: L1 to L3 say what to shoot again. Nothing seen in them is a fault in the garment system.**
**Corrected by `char51-ruling.md`:** the first strips never drew the inner side of the cape. What is said below
about it, the specks and the cape passing through itself is withdrawn, and every strip is judged again.

CHAR-41 may be set to `review`, and does not merge until C1 to C4 are done and the new strips are accepted.

## The code: accepted with fixes

What I checked and found right:
- The pose is the tick's: rows come from the entity's `Pose` at `model_placement_of`, after `anim.sockets`.
  `CharacterPose` is not read.
- Nothing reaches a hash, snapshot or replication: the system writes `CharacterCloth` and
  `CharacterClothStats` only. `check-server` has still to confirm the server side (C3).
- The lock on `Characters` is held only while `cloth_uses` copies; the sort is after it is dropped.
- Every row of the step 4 table is there. Colliders have no velocity on a tick that carries.
- An empty or short `Pose` is refused or read as far as it goes; I found no input that panics.
- Work is paired with garments in entity order and each job owns its data, so workers cannot change a result.
- A motion-matched character is posed through the same helper, `skeleton_of`.
- The quality is read each tick from the feed, which fits `Client::on_settings_applied`.

### The seven differences

1. **`CharacterCloth::positions()`: accepted.** It is read only, and it says its space and its tick.
2. **A following wind in "keeps the cape out": accepted.** It makes the test harder, and the 1 mm and 20 mm
   bounds are the plan's. The plan's text must say it (C1).
3. **The snap test looks after the step: accepted.** The cape hangs still first, so under 1 mm against over
   0.1 m separates the two cases, and the 10 m move is under the 16 m that carries by itself.
4. **A refused garment is carried on its next good tick: accepted.** A refused tick is a missed tick. No test
   shows it yet (C2).
5. **Capsules ignore the joint's own scale: accepted.** It agrees with `RagdollRig`, and the doc says so. The
   character's scale applies.
6. **`wear_garment` at the rest pose when there is no pose: accepted.** The first tick carries, so the change to
   the animated pose does not whip.
7. **A three-quarter side camera: accepted** for these strips. The gap between body and cape can be seen.

### Required

- **C1. The WP section.** It still says `todo`. Set it to `review`, not `done`, and add what was built: the
  seven differences, the cost of 40 capes, and under "Still open" that a garment can pass through itself,
  since `ClothDesc::self_collision` is off by default (seen in the pictures, below).
- **C2. A test for difference 4.** Refuse a garment that hangs still, move its character 10 m in those ticks,
  mend it, and check the cape's shape moved under 1 mm on the first good tick, as the crowd test does.
- **C3. Finish the runs.** All of `cargo test -p euc_client -p euc_char_render -p euc_physics`, the allocation
  test among them, `cargo run -p xtask -- check-server`, then after `git fetch origin main` the merge check,
  `cargo run -p xtask -- ci --affected --test-jobs 4`. A failure comes back here only if fixing it changes
  the design.
- **C4. Report the optimised cost** of 40 capes at `Medium` and at `High`, with the machine, against 0.6 ms.
  Being over does not block this WP: VER-20 decides it.

### Suggestions

- S1. The doc of `shots_for_the_look_check` says "from behind and from the side and behind", on a long line.
- S2. Add the running pace to `the_body_keeps_the_cape_out`: running moves the legs most.
- S3. In the guide's table: "It passes through itself: set `ClothDesc::self_collision`", with a word on cost.

## The look: refused for now

What I saw in all twelve strips, with parts of running, the turn (behind) and the stop enlarged:

| Shot | Seen | Judged |
|---|---|---|
| Standing | Hangs straight from the shoulder line, flat, the same in all eight | Good |
| Walking | Trails behind the legs, sways a little with the stride, soft diagonal folds | Good |
| Running | Streams out behind and flaps widely, from nearly level to about 45 degrees down | Believable, but see L2 |
| Sharp turn | Swings out wide, follows round, streams behind on the new heading | Good, but see L2 |
| Stop | Swings in, presses on the back and thighs with folds, and is nearly straight 40 ticks on | Good |
| Landing | A flat board in the air, at the landing and after it: no lift, no swing, no settling | Shows nothing (L1) |

- **The body.** No grey cuts the cape in any frame, including the stop, where it lies on the back and legs.
- **The shoulders.** The top edge holds its line in every frame. The cape stands clear of the shoulders
  because the test figure pins it 0.2 m behind the spine. That is the figure, not the system.
- **Itself.** Small red patches show on the dark inner side in the turn (frame 3, from behind) and the stop
  (frame 3, from behind). They look like the cape passing through itself. Accepted as a limit (C1).
- **Edges.** Moving edges are ragged by a pixel or so, and where the sheet is edge-on it thins to nothing and
  leaves loose specks (running, side, frames 1, 5 and 6). A sheet with no thickness does that at 300 pixels
  wide. Whether it flickers cannot be told from these frames.

Why it is refused: the plan asks that the cape settles after a landing and does not flicker or jump. The
landing drops a flat sheet straight down along itself, so nothing disturbs it, and frames 8 ticks apart (133
ms) cannot show a jump of one tick. The spacing was my plan's omission, not the builder's.

### Required

- **L1. A landing that tests something.** Let the figure go forward at 4 m/s through the fall and stop within
  ten ticks of landing, and take the strip long enough to see the cape come down and settle.
- **L2. Consecutive ticks.** For running, the turn, the stop and the landing, add a strip of eight ticks in a
  row from the side camera, over the liveliest moment: from tick 8 for running, the turn and the stop, and
  from two ticks before touchdown for the landing.
- **L3. The whole cape in the picture.** It reaches the picture's border in running (side, frames 5 and 6) and
  the turn (behind, frames 4 and 8; side, frame 4). Move the camera back or widen the frame.

Standing, walking and the present stop strips need no second look unless the simulation or the figure
changes. The new strips are judged by an agent who did not write the code. If the cape jumps between
neighbouring ticks, that is a fault in the code, and the code's acceptance is open again.
