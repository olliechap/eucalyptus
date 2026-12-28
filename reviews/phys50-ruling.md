# PHYS-49 and PHYS-50: queries that end at the band, and seams with meshes and fields

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `be3d6b35c`. A delegated ruling, not the owner's own. (M) measured here, in release, in a copy outside the repository; (R) read.

| Package | Ruling |
|---|---|
| PHYS-49 | **Approved with changes**: change 6, texts only |
| PHYS-50 | **Approved with changes**: changes 1 to 5 |
| One PR for PHYS-77, 75, 48, 49 and 50 | **Yes, commits not squashed** |

## PHYS-49

- *The bits.* None of 33,000 answers differs, and the band gives 7,105 of them, as the text says (M).
- *The path.* The probe is put back on every way out. A shape that the band does not take is asked again, as before (R).

## PHYS-50: what holds

- *A core in a sheet alone keeps its bits.* 3,000 places in a hilly field and 3,000 in a closed mesh slab: none differs (M).
- *A kinematic box beside a field.* None of 3,000 differs (M).
- *A mesh wall is not gone through from a floor that ends at it.* Of 2,209 places before a closed mesh wall 8 to 40 cm thick, 426 went through before and none now (M).
- *A panel between two mesh walls.* All 3,000 ended behind a wall before, and none does now. The way out is 3 m, over the top (M). Accepted.
- *The order.* Solids and sheets are sorted by collider and part. Triangles come in the order of the mesh's own tree, which is the same wherever the mesh is (R).

## PHYS-50: the faults

**1. Walls are gone through again.** 3,000 places each, half of them 500 m out, 8 ticks. The foot starts before the wall or in the nearer half of it. "Before" is the same code with sheets left out. The count is of those that now come out behind the wall, and before came out free on the near side (M):

| Scene | As built | With change 1 |
|---|---|---|
| Wall 8 to 40 cm on a sloped field | 212 | 0 |
| The same on a sloped mesh | 254 | 0 |
| The same on a hilly field | 207 | 38 |
| The same on a hilly mesh | 173 | 47 |
| Wall beside a closed mesh floor 0.6 to 1.1 m thick | 415 | 0 |
| Wall beside a closed mesh floor 8 to 40 cm thick | 12 | 0 |

One case: the foot is 5.5 cm inside a wall 33 cm thick, on a slope. It went back 43 cm and up. As built it goes through and comes out 40 cm behind the wall.

In the fifth scene 2,175 end behind the wall in all, for 1,015 before. Some of those start 25 cm in front of it, and were stuck before.

There are two causes:
- *Slopes.* A push out of the wall and uphill goes under the ground. The next look would find the way up, as it always has. But a sheet's only way out here is its slanted front, which leads back into the wall. So the second push is not found, and the far side of the wall wins.
- *Closed meshes.* The core is "behind" the underside of a slab too. No single way leads out of both top and underside, so none is found.

The survey did not see it. It asks whether the end is free, not on which side of the wall it is.

**2. Cost.** One contact query with the core 10 cm deep, the slowest of seven (M). A move can make eight or more.

| Ground | Alone: before | Alone: now | Beside a box: before | Beside a box: now |
|---|---|---|---|---|
| Cells of 1 m, flat | 6 µs | 12 to 46 | 7 to 11 µs | 13 to 15 |
| 20 cm, flat | 27 | 110 to 147 | 23 to 33 | 139 to 149 |
| 10 cm, bumps | 65 to 78 | 588 to 612 | 80 to 101 | 1,900 |
| 5 cm, bumps | 240 | 2,700 | 210 to 263 | **10,000** |

A sheet alone pays too, for an answer that is then thrown away.

**3. A fault that was there before.** A core in the top of a closed mesh slab 8 to 40 cm thick is pushed down through it, in 2,978 of 3,000 places (M). PHYS-31's band takes the underside for the deepest crossing. PHYS-50 does not change it, but "a sheet is never left by its back" does not hold for a closed slab.

## Required

### 1. A sheet that the next look gets out of is no reason to go another way

In `find`, after the own push, where nothing is lost (`is_lost` is false) and either all that it leads into are sheets, or what the core is in is itself a sheet:

- If there is no second push (`then` is `None`), every collider keeps its own answer.
- Otherwise one push for all is taken only if it goes along the front of a triangle that the core pierces, or for a field is under. It must also clear all of them, lead into nothing, and be no longer than the two pushes by `FLUSH`. The least such push counts. If there is none, every collider keeps its own answer.
- Everything else stays as built. A sheet that would be gone through for good still counts as now.

In `out_of`, a triangle that faces away from the push and is not pierced is passed over, unless it is a field's. It no longer makes the way infinite. If then nothing is left to go, the way is infinite.

With this all 14 tests of `seam.rs` and `sheet_tests.rs` pass unchanged, and all 14 scenes of the survey stay at 0 (M). The lists come from the scratch.

### 2. The cost

- With one collider about the core, `find` returns before any way is tried. The metre past the capsule is not looked at either.
- One contact query takes at most 1 ms on the 5 cm bumps beside a box, and at most twice as long as before with a sheet alone, on this machine. How is free: for instance, fewer fronts tried, or triangles whose box the way does not meet left out.

### 3. Tests, in `sheet_tests.rs`

1. A wall on a sloped field and on a sloped mesh, the foot in the nearer third of the wall: none comes out behind it.
2. A closed mesh floor 0.6 to 1.1 m thick with a wall beside it: none comes out behind the wall that came out before it without sheets.
3. The same floor beside a box that is level with it: left by the top (found: 0 of 3,000 left in, 789 before).
4. A core in a hilly field alone, and in a closed mesh alone: the same bits with sheets left out.
5. The survey's table also counts who ends on the far side of a wall.

### 4. A new package

"PHYS-31's band leaves a thin closed mesh by its underside", with fault 3 and its figures. The next free number, P4, S. It does not hold PHYS-50.

### 5. The texts of PHYS-50

- "A way that goes through is never taken" becomes "is not taken where there is another". After eight rounds, or where no way is left, the colliders keep their own answers (R).
- "A push leads into one if…" and "one that ends under a floor is weighed with the way back up" say what change 1 does. So does the head of `seam.rs`.
- "By up to 5 %" is measured again or goes.
- Known limits: the thin closed slab, with the new package's number; walls on hills, with the final count; the cost on dense ground.
- The module spec's "a push out of a solid never goes through it" gets the same mend.

### 6. The text of PHYS-49

"A warm scene of 18 contact queries" is 24 since PHYS-50.

## What must have run before each is `done`

**PHYS-49**
1. Change 6.
2. `cargo test -p euc_physics --features test-faults` on the final code, with every pin unchanged, `phys49_same` and `band_alloc` among them.
3. The PR's `xtask ci --affected`.

**PHYS-50**
1. Changes 1 to 5.
2. The first table again: 0 for the two slopes and the two closed floors, and at most 60 of 3,000 for each of the hills.
3. The survey at 0 in all 14 scenes, and the cost in change 2.
4. The same two runs as PHYS-49. `band_alloc` reads 0 with the new lists.

Then each is `done` by this ruling. If a gate fails, only that comes back.

## One PR

PHYS-77, 75, 48, 49 and 50 may go in one PR, not squashed.
- PHYS-50 with its changes stays last, so that it can be left out if it fails.
- `xtask ci --affected` runs once, on the final tip, after `git fetch origin main`. It counts for all five.
- What each package's own ruling asks to be measured is still owed for each. A package that misses its own gate stays in `review`, and does not hold the others unless a test fails.
- The PR's text names each package and says which bits change.

## Not run

Debug builds, clippy, `xtask ci`, `band_alloc`, the pins outside `band`, static batches with mesh parts, compounds beside sheets, two sheets that stand on each other beyond one field with one mesh wall (3,000 places, none differs), ARM and WebAssembly. The trial of change 1 allocated its lists and did not mend the cost.

# Addendum: the test for walls on slopes

Decision Maker (`claude-opus-5-6`), 2026-12-27, on the working tree with changes 1 to 6. A delegated ruling, not the owner's own. (E) from the evidence handed in; I read no code and ran nothing for this part.

**Accepted: test 1 of change 3 holds that none comes out behind the wall that did not before, with sheets left out.** My wording asked for more than PHYS-50 can give, and did not fit my own figures. With change 1, 240 of 3,000 on the sloped field and 281 on the sloped mesh came out behind the wall, as many as before, and no place of the 6,000 differed by a bit (M). Those ways through are older than this package. The cause handed in, that the ground's own front carries the core along where the ground falls away through the wall, fits this; I did not check it (E).

Asked for with it:
- The test compares each place with the same place with sheets left out, and not the two totals.
- "Known limits" of PHYS-50 names it: on ground that falls away through a wall, a core in both can come out behind the wall, as before, with the 240 and 281 of 3,000. The foot starts there before the wall or in its nearer half.

No package is filed for it. It needs a core that is in the wall and under the ground at once, and no game has asked.

**The gates of PHYS-50, by the figures handed in** (E):

| Gate | Found | |
|---|---|---|
| Slopes: 0 | 0 and 0 | Met |
| Hills: at most 60 | 38 and 47 | Met |
| Closed floors: 0 | 0 and 0 | Met |
| Level box beside a closed floor: 0 left in | 0 | Met |
| 5 cm bumps beside a box: 1 ms | 0.75 ms at the most | Met |
| A sheet alone: twice as long as before | As before | Met |
| Survey: 0 in 14 scenes | 0 | Met |
| `band_alloc`: 0 | 0 | Met |

Still owed before PHYS-49 and PHYS-50 are `done`: `cargo test -p euc_physics --features test-faults` on the final code with every pin unchanged, and the PR's `xtask ci --affected`. No further ruling is needed then.
