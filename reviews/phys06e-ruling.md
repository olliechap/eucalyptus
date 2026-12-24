# PHYS-06e: review and ruling (Decision Maker, 2026-12-23, `claude-opus-5-6` at high effort, read on 6693d8e58)

Paths are under `engine/crates/simulation/euc_physics/`; line numbers are that commit's. Findings come
from reading the code. Verdict: not ready; findings 1 to 6 must be fixed.

## Findings

1. **Critical. A body jointed to a static body panics the step when it crosses an edge.** `neighbours`
   drops static partners even for joints (`src/world/seams.rs:740`), so a door hinged to a wall is a
   group of one; `transfer` then hits "joined bodies move together" (`seams.rs:1414`). Static hook at
   x = -1, dynamic bob at x = +1, joined. `grid_restore_bodies` through `joined_to` takes the same path.
2. **High. `create_joint` can move a static body, and nothing refreshes its copies** (`grid.rs:672`).
   The old region loses the static with no copy left, the new one has it and its old copy, cached static
   trees are stale, and an earlier body-state snapshot is refused. Fix with 1: never move a static; hold
   the joint against the static's copy (or its world pose) in the dynamic body's region, and follow a
   teleport of the static.
3. **High. In a rewound view, `exclude_body` and `only_body` miss a body that has since crossed.**
   `filter_named` (`src/query_regions.rs:181`) uses the live route only, so a shooter's sweep in a past
   view hits its own hitbox, and `sweep_skipping_in` (`euc_gameplay_weapons/src/ballistics.rs:211`) fills
   its slots and loses a valid hit. The fix must handle A to B to A, where one region holds two inner
   handles for one body in the window.
4. **High. Bodies on a moving kinematic platform fall through it when the group splits.** Kinematic
   copies get empty solver flags (`src/world.rs:803`), and kinematic bodies link groups, so a long
   platform joins everything on it.
5. **Medium. Groups are split when another member's region would hold them** (`seams.rs:873`).
6. **Medium. A body-state restore wakes bodies asleep on a static's copy** (`grid.rs:965`): queue a
   static only when its pose changed.
7. **Medium. Joined clusters longer than the margin lose the ground**: statics are copied only as far as
   core plus 64 m and a joined cluster is never cut. The spec must say so.
8. **Medium. `group_too_large_for_a_margin_splits_and_is_counted` puts no load across the cut.**
9. **Medium. The ballistic test passes at 1e-5 m where the text claims equality, and never bounds the
   drift from the `f64` position.**
10. **Low, cost. A sleeping pile on an edge is searched every tick** (`seams.rs:807`).
11. **Low, cost. `find_links` sorts on x only** (`seams.rs:651`): bodies along an edge of constant x
    compare pairwise.
12. **Low, cost. A tick with a crossing walks every joint and touching pair and copies the shared
    `HandleMaps`** (`seams.rs:1123`, `1360`, `1385`).

Found sound: determinism, one region per dynamic pair apart from 2, no copies in queries, hashes,
snapshots, rewind or counts, the rewind hand-over, full snapshots, event merging, `step_subset`.

## Rulings

1. **Group rule: approved, amended.** (a) The region that holds all centres; otherwise the lowest
   handle's current region, then its home, then each other member's home in handle order, the first that
   fits; split only when none fits. (b) Kinematic bodies do not link groups by contact, and their copies
   are solid. (c) A static is never moved by a joint and never ties a group to a region. The spec text is
   "approved by delegated review", not Decided.
2. **Seam property row: approved as an exact row**: "bodies crossing region edges have exactly the pose of
   a reference with the same tick rule that stores its position as `f32` in the frame of the region
   holding it; zero violations". The test asserts exactly 0.0 and bounds the drift from an `f64` position
   at full size over 600 ticks (2 cm on 256 m regions, 15 cm on 2,048 m); the spec states that drift as a
   cost of `f32` storage.
3. **Unsolved contacts across a cut: accepted for now between two dynamic bodies only.** File PHYS-53,
   "contacts across a split group, and joined clusters longer than the margin", on PHYS-10; PHYS-13b
   depends on it, and PHYS-10's split leaves room to solve one island across two regions. Until then the
   spec states both limits (7 included), a test loads boxes across a cut and records how far they sink and
   that they recover without being thrown, and no vehicle or destruction gate relies on a split group.
4. **Sliding box: accepted as measured**, with an absolute cap of 4e-4 m on 2,048 m regions besides the
   control.
5. **`done` by delegated review once all hold:** (1) findings 1 to 6 fixed, each with a test that fails on
   6693d8e58: a body on a static hook crossing both ways; a joint to a static in the next region with
   bodies resting on it and a query after the window; `exclude_body` and `only_body` in views before a
   crossing, A to B to A included; a crate on a long kinematic platform over a seam; a group that fits
   only another member's home; a restore of all bodies under a sleeping pile. (2) Findings 7 to 9 and
   rulings 1 to 4 in the specs and tests. (3) A release step bench, grid against no grid: several thousand
   bodies with few near an edge, a sleeping pile on an edge, bodies strung along an x edge; fix 10 to 12 if
   they show, or file them. (4) PHYS-06d `done` first. (5) On the final commit: the full `xtask ci`,
   the four crates' tests, the determinism check, the seam tests 20 times in a row, both full-size
   release tests. (6) A fresh reviewer reads the fix diff for findings 1 to 4.

PHYS-09c, PHYS-13a and VEH-08 wait for the fixes.
