# PHYS-55 and PHYS-09b: review and ruling (Decision Maker, 2026-12-23, read on e64298a47 and 8311b155f)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read
from the code; the measurements are the authors'. It is the algorithm review PHYS-09b's spec asks for.

## A. PHYS-55: the code passes

1. **Medium, VEH-03's cost table.** The new row is the brush tyre only and does not say so; record the
   Magic Formula misses on terrain, and that Reduced on a mesh is over 3 us.
2. **Low, `ball_cast/ray.rs` `triangle_ray`.** The edge tolerance is about 1e-8 m for a 1 m edge, not 1e-10.
3. **Low, `tests/entry_points.rs`.** `an_exact_ray_reports_what_a_ray_reports` covers no compound and no
   rounded shape.

Rulings:
1. **PHYS-57 (P4, M): a fast chassis catches on a tilted seam between slabs.** Before VEH-06's traces are
   recorded; its code may start now. Do not shorten the reach; drop a speculative contact the body's
   motion would not reach within the tick. Gate: slabs, level to 20 degrees, 20 to 80 m/s, several ride
   heights, at least 60 starts each, no catch, and the 80 m/s pole test still passes. Run the same test on
   the in-house backend in PHYS-11. "Done when" includes the climb test back on 100 m slabs.
2. **PHYS-58 (P4, S): `raycast` misses height fields along cell lines.** Before the P4 gate; hitscan, lag
   compensation, line of sight, cover and movement use these rays. Cover `raycast`, `raycast_all`,
   `batch_raycast` and rewound rays, with vertical rays on the cell lines and corners of unturned fields.
   Preferred: when the backend misses a height field whose box the ray crosses, ask the exact test, so
   hits found today keep their bits.
3. The climb test's 2.4 km slab: accepted until PHYS-57.
4. The wheel step on terrain: carried to VER-20 with height-field and mesh rows for both tyres and both
   fidelities. No budget change. VEH-06 measures on terrain too. A hard limit missed on the reference
   machine means culling triangles in the exact sweep first.

## B. PHYS-09b: the design passes, with small fixes

1. **Medium, `narrow/midphase.rs` `gather_patches`, `is_cleared`.** Work grows with the square of the
   contact count; measure a 10 m body on 0.5 m cells. The fix goes to PHYS-09c.
2. **Low, `midphase.rs`.** Stable sorts can allocate past about 1,000 contacts: `sort_unstable_by` with a
   full tie-break.
3. **Low, `midphase.rs` `pair`.** With a mesh on a mesh, a ring round a post loses its overlap, since the
   middle of its box is inside the post. State it.
4. **Medium, `narrow/tests/matrix.rs`.** The "unproven" assertion can hide accuracy failures: report
   accuracy first.

Rulings:
1. Two-sided meshes: PHYS-09c's first step. A closed mesh wound outwards is one-sided; anything else gets
   both windings; content may opt in to one-sided. Height fields stay solid below.
2. Seams between separate colliders: the step's detection, as PHYS-09d (P4, M), after PHYS-09c and before
   PHYS-11's suite. Gate: `a_floor_in_pieces_is_as_smooth_as_a_slab` with separate colliders, across
   batches and region edges, plus two terrain tiles at a ridge.
3. Mesh on mesh with A solid and B two-sided: accepted. PHYS-09c refuses a mesh on a dynamic body, with an
   error that points to compounds.
4. Limits. Accepted: 0.54 mm too far in 2 of 100,000; 211 us for a cylinder any way round on flush boxes.
   Names over a rim: PHYS-09c carries impulses by position and tests rocking at 1e-3 rad. Must be fixed in
   PHYS-09c: while a body's middle is in front of a closed mesh it always has a contact pushing out.
   PHYS-09c measures `bench_city_step` with in-house detection, reuses the contacts of pairs that have not
   moved, and reports before PHYS-10 starts.
5. The unproven searches at 3,000 cases a pair belong to PHYS-09a and block its `done`. Establish: 3,000
   and 5,000 cases on 564a23e5d and on PHYS-09b; each failing pair's depth, why its search ended, the width
   of its bounds and its true error; then a random stream per pair, so that more cases always include
   fewer, at 3,000, 5,000 and 20,000. If every error is within 1e-6 m, state a bound on count and width
   for cylinder pairs in place of "none unproven" and correct both docs. If not, fix the search, which
   needs a fresh reviewer.

## C. `done`, each on the full `xtask ci` with cargo-deny on the final commit

PHYS-55 with A carried out. PHYS-09a with B5 closed, before PHYS-09b. PHYS-09b with findings 2 and 4 fixed,
1 measured, 3 stated, PHYS-09d filed and the rulings written into PHYS-09c, golden bits unchanged. No
further reviewer unless kernel arithmetic changes.
