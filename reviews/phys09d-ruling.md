# PHYS-09d: algorithm review and ruling (Decision Maker, 2026-12-25)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort, read and run at
`aa053e63`. **Approved behind the switch once the one change of the "Second look" at the end, read at `08b245f6`, is in.** What
follows down to there is the first look. Fast bodies pass every seam, but bodies at rest on a floor in pieces do not stay
at rest, and some fall through. It may merge behind the switch once the changes below are made and `weigh`,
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

## Second look (Decision Maker, 2026-12-25)

Delegated review, by `claude-opus-5-6`, read and run at `08b245f6`. **Not approved yet: one change is left.** Floors in
pieces are mended. On rough terrain in tiles some boxes sink into the ground, and without the package they do not.

### The six changes

| Change | Met? |
|---|---|
| 1. No foot dropped, one always left | On boxes, hulls, flat meshes and flat fields, yes. On sloping tiles no: bug E |
| 2. The same in a compound | Yes |
| 3. Tests | As asked, yes. They have no rough ground, where E is. In a batch "without the package" is the package itself, as the switch turns off only the weighing; the backend's row covers it |
| 4. No impulse that was not given | Yes: 0 of 18,526 told ticks too high on floors with steps to 0.4 mm |
| 5. Ground tied by a joint, ground that moved | Yes |
| 6. Build spec | Mostly; see below |

Tried besides, and held: tall, round, hull and four-legged bodies and stacks, set down and let fall, on floors level,
sloping, with tilted pieces and with pieces of 0.4 m, steps 0 to 3 mm. Fewer stay awake than on the backend's detection. In
400,000 single poses on level floors, steps, walls, ramps and heaps of boxes, what is left always clears the body.

### Bug E: boxes sink into rough terrain in tiles

Boxes let fall at up to 2 m/s, 1,800 a row, on 16 m of ground with a random height each metre, as one field or as 64
tiles of 2 m. Those with a corner over 3 cm deep for 10 ticks or more in 4 s:

| Heights, either way | One field | Tiles, without the package | Tiles, now | With the trial change |
|---|---|---|---|---|
| 2.5 cm | 0 | 0 | 4 | 0 |
| 7.5 cm | 0 | 1 | 6 | 0 |
| 15 cm | 0 | 0 | 9 | 0 |
| 25 cm | 0 | 0 | 12 | 0 |

They stay in for over 3 s, up to 47 cm deep. In another run a plank at 12 m/s went through. Four tiles a side do it too, and
tiles of meshes: 5 and 4 boxes at 7.5 and 25 cm, 0 before, 0 with the trial change.
The cause is in `judge`, for a contact over 2 mm deep at a tile's rim:

1. What `over_rim` and `at_rim` give in its place is not asked to clear what the contact touched. `at_rim` may answer with
   a triangle that the body is still 0.5 mm clear of, in place of a contact 13 mm deep.
2. The contact is dropped for a rival found from 1 mm off. The solver looks from farther, may find another there, and
   then has neither. In 80,000 poses on tiles all were lost in 2 at a reach of 2 cm, 9 at 20 cm and none at 2 mm.

### Rulings

1. **Golden hash `919cec6f...`: approved, for another reason than the one given.** All of it is the leaning. With both
   halves of that off the hash is the old one, whatever `INTO` is; with `INTO` back at 0.05 mm it does not change. 10 of 1,200
   cases differ, all on the compound: most keep a contact or a point more, others turn by less than 0.02 rad.
2. **`runs_into`, `cleared_by`, `is_held_by`, `upright`, `turn` and the marks on points not sent: approved.**
3. **Costs: confirmed.** City 17.1 ms, tiles 54.
4. **In-house detection: the same six tests differ, no others**, in the 16 suites run.
5. **Status: stays `review`.** It does not merge before the change below. Then it may, behind the switch, with no third
   look if only `judge` and what it calls in `narrow/beside.rs` change.

### Required before merge

1. A push from `over_rim` or `at_rim` is taken only if it clears the contact's own points (`clears`), and else the contact is
   judged on as if there were none. A deep contact that another's `at_rim` push clears takes that push and is not dropped.
   Tried here: the last column above, `euc_physics`' unit tests, `beside`, `unreached` and `detection` pass, and the tiles bench
   goes from 54 to 56 ms.
2. A test of it: the table's 25 cm row, on fields and on meshes, no more bodies deep than on one field. And single poses to
   15 mm deep on rough tiles: what is left clears the body, as the one field
   sees it, wherever the contacts unweighed do, seen from 2 mm, 2 cm and 20 cm off.
3. The build spec:
   - The golden hash changed by the leaning, not by the distances.
   - Tiles against one field: 24,000 more poses to 20 mm deep gave 7 not alike, all on the saddle, one hull pushed 160 mm where
     17 would do. So "3 of 48,000" and 95 mm are not the bound; a body that is no solid may also lose its contact.
   - Tiles tilted by up to 0.03 rad, whose rims do not quite meet: 9 of 80,000 poses, hulls on fields, are left up to 11 mm deep
     where each contact by itself would clear them. The trial change does not mend these. A limit, for PHYS-11.
   - "All made" once this is, with E and its test named.

**PHYS-11** also gets: the same rooms with loads on the boxes and at 12 m/s, where tiles are still a little deeper than one
field after the trial change.

The review's tests were taken out of the tree. `xtask ci` was not run.

### After the second look (the implementer's note)

The change is in, in `narrow/beside.rs` only. It goes further than the trial. Single poses on rough tiles still lost a deep
contact with the trial's change, in 5 shapes of 20,000. So a deep contact now takes the least push that clears it, whichever that is,
and where that one goes for another in its turn the last of them, if it clears it too. The table's rows on fields and meshes
at 25 cm are 0. One shape of 72,000 is left in, 1.9 mm deep. Tiles against one field: 4 of 48,000 differ. The tiles bench is at 55 ms.

## Code pin row

**Approved** (Decision Maker, delegated), read at the commit before this row; nothing was run. `engine/ci/code-pins/allow.ron` gains the `Detector::look_around` row, class `call-only`, between `character/rows.rs` and `local_frame/composite.rs`. The function only calls `meets`, once for each near pair, and passes it to nothing. What outlives the call, `Beside`, holds handles, engine shapes, placements and numbers. The one caller, `PhysicsWorld::advance`, passes a closure that borrows the step's hooks and compares two layers. `detect.rs`, `detect/` and `narrow/beside.rs` have no `thread_local!`, mutable static or thread. `pending_max` stays 201. No other change under `engine/ci` is approved.
