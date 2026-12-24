# VEH-03's cornering fix, PHYS-13a and PHYS-09a: review and ruling (Decision Maker, 2026-12-23, read on f9dae27b1)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read
from the code; the measurements are the authors'. It is the narrow-phase algorithm review PHYS-09a's
spec asks a person for.

## A. VEH-03

Finding 1 of `vehicles-cloth-ruling.md` is closed: the slide comes from the wheel's real spin along and
across together. The low-speed damping change is right, and the test is sound. Low: the test covers slip
to one side and side force only; add negative angles and the force along the wheel (not blocking).
A reloaded model's material or layer not reaching vehicles that have a collider: accepted; say on
`VehicleModels::insert` to respawn the vehicle or set its `Collider`.

## B. PHYS-13a

1. **Medium, `bulk_grid.rs` `grid_drop_emptied`.** It removes a compound's body through the path for
   bodies without joints, so a joint held in another region stays in the maps for good. Split jointed
   bodies off as `grid_destroy_bodies` does; test it in one region and across an edge.
2. **Low, `bulk.rs`, `bulk_grid.rs`.** A refusal is not clean when an earlier body in the list names an
   entity that already has a body. Check every description before inserting any.
3. **Low.** Two `expect`s can panic on content: a batch part beyond the 4,096 m range. Return
   `OutOfRegion` while planning.
4. **Low.** A body frozen while awake costs 0.26 us a step; correct the comment. PHYS-13b removes it.
5. **Low.** `state_hash` covers bodies only; the replay test compares `seen` and `probes` too.

Rulings:
1. Frozen debris is static: accepted. DEST-07 never freezes what rests on a mover or a vehicle, unfreezes
   or removes frozen debris inside a `GeometryChanged` box, prefers sleeping bodies and spreads large
   counts over ticks.
2. 500 damaged props go through batch staging, off the thread: accepted. For DEST-04 and DEST-08: chunks
   are parts named by `user_tag`; staging calls `prepare_part_removal`; damage that arrives between
   staging and insert is a few swaps; a later break swaps the chunk's part for one child, then detaches
   it; handles are never compared between peers.
3. Budget rows, physics' share of DEST's, which do not change: 40-chunk activation, prepared, 0.03 ms
   target and 0.075 hard; 200 chunks let go, 0.35 and 0.70. Judged on the reference machine at the worse
   of one region and an edge; recorded as missed here and carried to VER-20. A first cut in a cell gets
   no looser row: PHYS-56 (P5, before DEST-04's gate), a batch marked destructible is staged in pieces.
   An unprepared cut gets no row; warn in development builds. Everything else is printed only.

## C. PHYS-09a: the algorithms pass

1. **Medium, `narrow/tests/matrix.rs`.** The deep-overlap test skips `None` uncounted. Assert that the
   reference finds no overlap there, and a least count of overlaps.
2. **Medium, `narrow/tests/matrix.rs`.** The loose bars apply to every pair. They are accepted for a
   cylinder with a cylinder or capsule only; every other pair keeps 1e-6 m and 1e-5 m, and one that then
   fails is a finding.
3. **Low, `narrow.rs`.** EPA's error bound is dropped, so a search that ends early is silent. Count it.
4. **Low, `tests/reference.rs`.** Points are checked for lying outside their shapes, not inside. Bound
   both sides for flat pairs.
5. **Low, for PHYS-09c.** Equal boxes stacked corner on corner can swap ids on 1e-8 m of jitter.

Rulings for PHYS-09c:
- `euc_physics` builds `narrow::Hull` once, at registration, shared by content hash: a cooked hull from
  its stored triangles, bare points from the hull the backend already built. A hull it refuses is refused
  at registration. PHYS-11 names a replacement before the backend goes.
- Warm start: last tick's normal is one extra seed direction for EPA, kept in the manifold and in full
  snapshots. Same bits after a full restore, and within 1e-6 m of cold but for nested round pairs. Match
  points by position when ids differ, and prefer points already held.

## D. `done`

On the full `xtask ci` with cargo-deny. VEH-03 has met its last review condition (after VEH-04 and
VEH-02). PHYS-13a after PHYS-06d and PHYS-06e, with B carried out. PHYS-09a with C1 to C4 carried out, the
5,000-case release matrix run again and the golden bits unchanged. Small fixes need no further reviewer;
a change to kernel arithmetic, or a pair that fails the tighter bars, does.
