# PHYS-80: a thin closed mesh is left by its top

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `a694c6778`. A delegated ruling, not the owner's own. (M) measured here, in release, in a copy outside the repository, with the old and the new `sheet_push` side by side; (E) from the evidence handed in; (R) read.

**Approved with changes.** The mend is right, and it does more than was asked. The code stays as it is. The changes are to texts and one test: the build spec says that open meshes and height fields are left as before, and they are not. No further ruling is needed once changes 1 to 3 are in and "What closes it" holds.

| Question | Ruling |
|---|---|
| a. The nearer front where two pierced ones face apart | **Approved** |
| b. Closed buildings, boxes, corners and edges | **Approved. Much better than before** |
| c. Dense meshes | **No slower** |
| d. The known limit | **True, but too narrow and hard to read: change 1** |

## What was tried

3,000 places in each scene, half of them 500 m out, 8 ticks of standing still. "Bad" is an end in or under the solid, or outside the room (M). The foot of the core is up to 17 cm deep in the first columns, and 17 to 50 cm in the last ones:

| Scene | Bad before | Now | Bad now, not before | Deeper: before | Now | Bad now, not before |
|---|---|---|---|---|---|---|
| Valley, slopes of 0.4 to 4, mesh | 38 | 38 | 0 | 112 | 112 | 0 |
| The same, field | 0 | 0 | 0 | 0 | 0 | 0 |
| Ridge, slopes of 0.4 to 4, mesh | 5 | 0 | 0 | 53 | 0 | 0 |
| The same, field | 0 | 0 | 0 | 0 | 0 | 0 |
| Spikes in cells of 20 to 60 cm, mesh | 5 | 0 | 0 | 19 | 2 | 2 |
| The same, field | 3 | 0 | 0 | 15 | 1 | 1 |
| Hills, mesh | 0 | 0 | 0 | 0 | 0 | 0 |
| A step that is cut in under its edge | 15 | 0 | 0 | 21 | 0 | 0 |
| A ledge folded out over the floor | 1,228 | 0 | 0 | 1,269 | 154 | 1 |
| A slot between two walls of one mesh | 42 | 42 | 0 | 42 | 42 | 0 |
| A sheet folded like a saw | 0 | 0 | 0 | 0 | 0 | 0 |
| A thin sheet folded like a Z | 1,353 | 0 | 0 | 1,394 | 0 | 0 |
| A closed box, each side 8 cm to 2 m | 552 | 0 | 0 | 1,014 | 0 | 0 |
| A room of six boxes in one mesh, by its walls and corners | 2,969 | 0 | 0 | 3,000 | 0 | 0 |
| A hollow room with a thin shell | 2,966 | 0 | 0 | 3,000 | 0 | 0 |
| The top of a fence | 0 | 0 | 0 | 0 | 0 | 0 |
| A closed slab 4 to 16 cm thick | 3,000 | 0 | 0 | 3,000 | 0 | 0 |
| A closed wedge | 2,327 | 0 | 0 | 2,576 | 0 | 0 |
| Steps of closed boxes in one mesh | 2,984 | 0 | 0 | 3,000 | 0 | 0 |

- *The way out is no longer on the average* in any scene up to 17 cm, and up to 28% shorter in the open ones that fold (M).
- *A head in a ceiling.* The core is up to 50 cm into the underside of a closed slab, from below. 2,986 of 3,000 were not put back below it before, and now all are (M).
- *The slot and the valley* are the same as before in number. They are not this package's.
- *Cost.* The same to within 1 µs in cells of 5 cm to 1 m, mesh and field: 219 µs before and 220 now at 5 cm (M).

**Deeper than about half its height** the core is nearer to the other side, and goes there. With the foot 60 to 105 cm deep, 2,954 of 3,000 on the closed slab end under it, for 3,000 before. Open meshes that fold, spikes and wedges can also be worse there than before (M):

| Scene, 60 to 105 cm deep | Bad before | Now | Bad now, not before |
|---|---|---|---|
| Closed wedge | 2,658 | 2,275 | 291 |
| Sheet folded like a Z | 1,495 | 1,287 | 262 |
| Spikes, mesh | 148 | 43 | 30 |
| Spikes, field | 63 | 33 | 28 |
| A step cut in under its edge | 35 | 16 | 16 |
| A ledge folded out | 1,282 | 984 | 15 |
| Saw | 1 | 6 | 5 |

Accepted. Nothing in the mesh says which side the core came from, and the sums are better in all but the saw. The nearer front is the right rule.

## Required

### 1. The build spec, PHYS-80

- "A mesh with one side, and a height field, are left as before" goes. It is not true (M): with the core up to 17 cm deep, 1,655 of 3,000 answers differ on a height field with a ridge, 1,143 on one with spikes, 1,810 on a ridge of a mesh and 867 on hills of a mesh. Instead: "An open mesh, and a height field with slopes that face apart, can be left another way than before, and by a shorter one as a rule."
- Known limits: "A core that is deeper than about half its height is left by the side that it is nearer to, which can be the underside. So are open meshes that fold over themselves, and thin spikes." With the slab's 2,954 of 3,000 at 60 to 105 cm.
- "Built" also says that a head in a closed ceiling is put back below it.
- This file is named.

### 2. The other texts

- `progress.md`: the bits of a character's move change where its core is in a mesh, or in a height field with steep slopes that face apart. Ceilings and closed rooms are named beside the thin floor.
- The head of `band.rs`, "A segment across a sheet": it still says that the push is the front that clears every crossed triangle. It says what is passed over, and that the nearer front is taken where none clears all.
- PHYS-31's "Built" gets a pointer to PHYS-80 at the same sentence.

### 3. One more test, in `sheet_tests.rs`

A closed slab with the head of the core 1 to 50 cm in its underside: it ends below. And a room of six closed boxes in one mesh, 6 to 40 cm thick, with the foot up to 17 cm in the floor, by the walls and in the corners: it ends in the room, on the floor.

## What closes it

1. Changes 1 to 3.
2. `cargo test -p euc_physics --features test-faults` on the final code, with every pin unchanged.
3. `xtask ci --affected`, after PR 1204 is in main and `git fetch origin main`.

Then PHYS-80 is `done` by this ruling. If a gate fails, only that comes back.

## Not run

Debug builds, clippy, `xtask ci`, the pins and the rest of the suites (297 tests and 23 programs passed in release, E), PHYS-50's scenes with boxes beside the slab (2,825, 2,788 and 745 bad before and 0 now, E), scaled or leaning meshes, ARM and WebAssembly.
