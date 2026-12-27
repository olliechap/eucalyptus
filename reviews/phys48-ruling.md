# PHYS-48: a character at a seam between two colliders

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `7926d6049`. A delegated ruling, not the owner's own. (M) measured here, in release, in a copy outside the repository; (E) from the evidence handed in; (R) read.

**Approved with changes.** Both departures from the plan are sound, and flat floors are left by their top. But where a floor ends at a wall, or at the foot of a ramp, one axis that clears both is often the far side of the wall or under the ground, and the old answer was better. Change 1 takes that away and keeps all that the package gains. PHYS-48 may be `done` when changes 1 to 4 are in and "What closes it" holds. No further ruling is needed then.

| Question | Ruling |
|---|---|
| 1. Only what is in the way joins | **Approved. But the one push for all is not always the right one: change 1** |
| 2. Flush is within 0.1 mm | **Approved.** 500 m out a place is rounded by 0.03 mm |
| 3. Order, `f64`, allocations, cost, lone colliders | **Approved, but for change 2** |
| 4. Tests | **Good for floors. No wall beside a floor and no ramp: change 3** |
| 5. PHYS-49 and PHYS-50 | **Both stand. PHYS-50 gets a line: change 4** |

## The fault

A floor ends at the face of a wall that starts below it and is 3 m high. The foot of the core is 10 cm under the floor's top and 1 cm inside the wall. The wall's own push is 1 cm back, into the floor. As built both are then cleared at once, and the least axis for that is through the wall. Before, the character went back by its radius and then up out of the floor. Where it is after 8 ticks of standing still (M):

| Wall | Before | As built | With change 1 |
|---|---|---|---|
| 0.3 m thick | 0.38 m back, 0.47 up: in the room | **0.66 m on: behind the wall** | As before |
| 0.5 m | the same | **0.86 m on: behind the wall** | As before |
| 1 m | the same | **still in the wall, its surface 1.3 m deep** | As before |

At the foot of a ramp it is pushed down through the ground: with the core 9 cm deep and 5 cm behind the seam, 1.87 m down in one case, for 0.46 up before (M).

12,000 random places for each kind of scene, half of them 500 m out, 8 ticks each (M). "Left inside" is a surface over 5 cm deep at the end. "Farther" is out both ways, but over 5 cm farther than before:

| Scene | Left inside: before | As built | With change 1 | Inside now, out before: as built | With change 1 | Farther: as built | With change 1 |
|---|---|---|---|---|---|---|---|
| Wall beside a floor | 958 | 357 | 0 | 274 | 0 | 2,483 | 56 |
| Wall on a floor | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| Corner of a room | 1,361 | 440 | 59 | 280 | 43 | 2,264 | 371 |
| Stairs of flush boxes | 4,289 | 0 | 0 | 0 | 0 | 4 | 668 |
| Four boxes that overlap at random | 605 | 371 | 381 | 9 | 25 | 405 | 338 |
| Floor and a ramp | 239 | 361 | 0 | 308 | 0 | 1,800 | 0 |
| Floor of panels 6 cm thick | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| Wall beside a ceiling | 672 | 397 | 0 | 282 | 0 | 2,337 | 91 |

With change 1 a character goes farther on stairs than before in 668 places, and in the six looked at it goes up on a step and not out at the back of them. That is right (M).

These places are rare in play: the core has to be in a solid, so the character is over 33 cm deep. But they are what this package is about, and to come out behind a wall or under the map is worse than to go 38 cm aside.

## What else was looked at

- *Only what is in the way joins.* A wall on a floor gives the same bits as before in all 12,000 places (M).
- *The order.* The solids are sorted by collider, part of the batch and part of the compound, so the tree's order does not matter. All is `f64` with `+ − × ÷ sqrt` (R).
- *Rewound and region worlds.* The second look goes through the same trees and the same filter as the first, so it sees the same colliders where they are in that view (R). Sensors, layers, tags and bodies left out stay out. The engine has no one-way colliders.
- *Cost.* One comparison for each contact until a core is within 0.1 mm of being inside. A core in a dynamic box asks once more for nothing, which is fine (R).
- *Round edges.* No shape that a game can give has them. In the strip where two borders meet, the core is in neither inner box and nothing joins; the test leaves that strip out. Accepted, and to be said (change 4).
- *Without the change* seven of the eight tests in `seam.rs` fail; the eighth is the one that says what must not change (M).

## Required

### 1. The least way out, not only the least single axis

For each collider that the core is in, where its own least push leads into something, compare three ways in `find`:

- **a.** Its own axes, each with the travel that clears it alone: the least that leads into nothing.
- **b.** The one axis that clears all, as built.
- **c.** Its own least push, and from there the least push out of all that it leads into, which itself leads into nothing (back into the first one counts as something). The two travels are added.

Then:
- c is less than the lesser of a and b by more than `FLUSH`: nothing is joined, and every collider keeps its own answer. Each push of the mover is longer than its travel by the radius, so the next look finds the second one, as before this package.
- Otherwise a, if it is less than b by more than `FLUSH`. Only its own collider is taken, and the others keep their answers.
- Otherwise b, as built.

*Leads into* gets one more case, for all three: a solid that the core is deeper in where the push ends than where it began, by over 1e-6 m. As built, a core that is not far under the top of the next tile is not seen to go into it, since the top is its nearest side all along.

```rust
near.max(far) < FLUSH && is_entered || near < s.separation(seg, probe).min(0.0) - 1e-6
```

The lists that this needs come from the scratch. All eight tests of `seam.rs` pass with it unchanged, and so does the rest of the crate's `--lib` run, 286 in all (M).

### 2. A character is not a wall

The plan leaves characters out of the union. `contacts_local` takes every static collider, so one with `character` set on a fixed body joins, and its push is reported as a wall's. Add `&& !e.character` to the filter.

### 3. Tests, in `seam.rs`

1. `a_wall_beside_a_floor_is_not_gone_through`: walls 0.3, 0.5 and 1 m thick, the foot 1 and 5 cm inside and 10 cm down, at 0 and 500 m. It ends on the room's side, up out of the floor.
2. `the_foot_of_a_ramp_is_left_upwards`: a floor and a ramp of 0.1 to 0.8 radians whose top edges meet, places at random to 35 cm on both sides and 17 cm down. None ends lower than it began, and none ends inside (found: 0 and 0 of 10,000, and 37 cm up at the least).
3. Stairs of flush boxes: none ends inside.
4. A fixed box with `character` set beside a static one: both keep their answers.
5. `band_alloc` counts a wall beside a floor too, so that a and c are in it, and reads 0.

### 4. The texts

- The head of `seam.rs`, the build spec's "Built (the seam)", the module spec and `progress.md` say what change 1 does. "The axis that clears them all by the least travel" alone is no longer true.
- The build spec gives the table above with the final code's figures, and names what is left: corners of a room where three pushes are needed, boxes that overlap at random, and the strip between round borders.
- PHYS-50's Scope: "The three ways of PHYS-48 are compared here too: a wall beside a terrain is not gone through." PHYS-49 stands as filed; its test also counts one query at a seam.
- This file is named.

## What closes it

1. Changes 1 to 4.
2. The table's scenes on the final code: "inside now, out before" is 0 for the wall, the ramp, the stairs and the ceiling, and under 1% elsewhere.
3. `cargo test -p euc_physics --features test-faults` with every pin unchanged, and `xtask ci --affected`.

Then PHYS-48 is `done` by this ruling. Until then it stays in `review`. If a gate fails, only that comes back.

## Not run

Debug builds, clippy, `xtask ci`, the tests outside `--lib`, `band_alloc`, the `test-faults` pins, ARM and WebAssembly. The trial of change 1 allocated its lists. The 15,628 of the evidence was not counted again.
