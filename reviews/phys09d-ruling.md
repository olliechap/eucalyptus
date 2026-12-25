# PHYS-09d: algorithm review and ruling (Decision Maker, 2026-12-25)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort, read and run at
`aa053e63`. **Not approved yet.** Fast bodies pass every seam, but bodies at rest on a floor in pieces do not stay at
rest, and some fall through. It may merge behind the switch once the changes below are made and `weigh`,
`runs_into` and `is_cleared` have had a second look. With the switch off nothing changes.

## Bugs found, all only with in-house detection on

- **A. Bodies at rest rock, creep and never sleep.** 200 flat boxes set down on 1 m pieces whose tops differ by at most the
  step either way, 10 s, friction on. Without this package, and on the backend's detection, all 200 sleep and none creeps.

  | Step | Separate boxes: awake | Crept, at most | Separate meshes: awake |
  |---|---|---|---|
  | 0 | 1 | 60 mm | 1 |
  | 0.01 mm | 21 | 150 mm | 18 |
  | 0.05 mm | 20 | 151 mm | 22 |
  | 0.2 mm | 51 | 206 mm | 47 |
  | 0.4 mm | 76 | 218 mm | 62 |

  0.01 mm is `f32` rounding. Height fields are clean. There are two causes:
  1. A contact that leans 1e-4 rad or more from the one that holds the body is dropped, or turned into one point. It clears
     as a push, but it was one of the body's feet: the body stands on one piece, tips, and stands on the next.
  2. "Of two one is always left" does not hold. A contact is judged by the solver's points and its rivals by points
     found again. Where the two disagree (one within 1 mm of a wall and one not) each clears the other. A plate at rest
     lost all its floor and fell freely for 6 ticks, 5 cm.
- **B. Bodies fall through a floor in one batch.** The same test, 400 boxes a step, those that went through:

  | Step | Before | Now | Backend |
  |---|---|---|---|
  | 0.01 mm | 15 | 0 | 0 |
  | 0.05 mm | 7 | 0 | 0 |
  | 0.1 mm | 7 | 10 | 0 |
  | 0.2 mm | 5 | 33 | 0 |
  | 0.4 mm | 2 | 39 | 0 |

  PHYS-09b's defect; the change to `midphase.rs` mends it for small steps and makes it worse for larger ones.
- **C. Impulses the solver did not give.** A dropped contact keeps last tick's impulse until the next, and the points a
  turned one loses keep theirs for as long as they last. Impacts add them up: 693 of 16,825 pushes on two tiles were
  told too high, and in another test one of 228 N s where nothing was given. They also warm start the contact when it is kept again.
- **D. Ground that a body does not collide with is weighed.** `look_around` checks layers but not joints, whose contacts
  are off by default. A box tied to one slab and hanging over the edge of the next was held up instead of falling.

## Rulings

1. **Algorithm: the idea passes, the dropping does not.** Order, platform, locks, handles, snapshots and allocation are
   sound: one lock at a time, sorted lists, nothing kept between ticks but the mark on a dropped contact.
2. **Gate: met as written, and it was too narrow.** Run again: 0 of 36,000 fast boxes, 0 of 2,160 on a region's edge, the
   ridge, step, wall and lip, and VEH-12's car. The boxes slide without friction or are single poses, on pieces
   laid flush. None is left to rest. The gate gains the tests of change 3.
3. **"Limit the search by place": the deviation is accepted.** On another rough field a step takes 0.64, 2.7 and 7.1 ms
   at 5, 10 and 15 m: 4.3 and 2.6 times for 4 and 2.25 times the area. The instruction counts were not checked.
4. **Cost: accepted behind the switch, not as the default.** City 16.9 against 16.3 ms; tiles 50.8 against 19.1.
5. **Limits: accepted, but the terrain one is wrong as written.** The same 48,000 poses give 8 not alike. Three are pushed
   far too deep (0.33, 0.19 and 0.11 m where 2 to 19 mm would do), not one.
6. **The six tests that differ on in-house detection: confirmed, no others.** Left to PHYS-11.

## Required before merge

1. No contact that carries a body is dropped for one that pushes nearly the same way. Let it push that other's way and
   keep its points, and the same where `turn` hardly turns it. Tried here at 0.02 rad, with a contact and
   its rivals judged alike: all 200 sleep in every row of A, and the step's gate still passes. `a_floor_in_separate_colliders_is_as_smooth_as_a_slab` then
   fails in 39 poses, as a contact leans on one that itself leans; it must lean on the last of them. Judge a contact and
   its rivals by the same points, so that one is always left.
2. The same for the parts of one compound.
3. Tests for both, for boxes, meshes, fields and one batch, steps of 0, 0.01, 0.05, 0.1, 0.2 and 0.4 mm, in the open, beside
   a wall and in a corner, at least 200 bodies a row: as many asleep after 10 s as on the backend's detection, none creeps
   farther than there by over 1 mm if it lies flat, none sinks over 1 mm more than without the package.
   In `narrow/tests/seams.rs`, steps between pieces, and whatever touched before is still held by something.
4. A point the solver was not given has no impulse, in impacts the same tick and in the next warm start. A test.
5. Ground whose contacts with the body are off through a joint is left out, and so is ground whose collider has moved
   since the last tick: it is weighed at its old place now, not "a tick later". No harm was found from the second. A test
   for the first.
6. The build spec: ruling 5's numbers, "contacts that are dropped keep no impulse", the limits of A and B until
   mended, and the bench rows after the changes.

## Follow-ups

- **PHYS-10.** Run change 3's tests on the new solver.
- **PHYS-11.** Before the switch turns: the cost of a border, about 32 us a body; the three deep pushes on tiles; kinematic
  ground beside static ground; the six tests; change 3's tests in its suite.

The review's tests were taken out of the tree. `xtask ci` was not run.
