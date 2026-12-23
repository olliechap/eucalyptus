# Physics and vehicles recut: ruling (Decision Maker, 2026-12-23, read on 8e78c6522 plus the PHYS-06d speed-up)

Delegated review under Ollie's standing project instruction (decisions that would go to him go to a
Decision Maker agent). The instruction names Opus 5.5 at high effort; this session's agent tool could
not select that version, so the ruling was made by `claude-opus-5-6` at high effort. Asked by the
thread that closes PHYS-06d, after Ollie asked on 2026-12-23 for Phase 5 to move faster.

## 1. PHYS-06d's rows over 5%: accepted, with conditions

The physics spec's Perf row allows a regression over 5% when it is approved; this approves these rows
only, and no budget row changes. The numbers are in PHYS-06d's Built paragraph.

- Rays, sweeps, closest points and moves over the whole city meet the 5% rule.
- Accepted: projectiles (30 ns each, within the runs' 1 to 2 point noise of the limit), overlaps
  (38 to 46 ns of fixed routing on a very cheap query), recording on a corner, and rewound views
  (the ratio is large because the base is tiny: 16 views cost at most about 16 µs a tick).
- Accepted: 500 rewound rays, under the 0.3 ms hard limit but only just. They are over the 0.15 ms
  target, which PHYS-19 already missed; the row is not to be written up as met.
- Moves at a seam: the time is accepted (about 8 µs, against 8 µs target and 15 µs hard). The
  allocation is not accepted as final: it breaks physics invariant 1.

PHYS-06d may be marked `done` by delegated review once: (1) the full `xtask ci` passes on the
committed tree, cargo-deny included, with the four crates' `cargo test`; (2) the bench is committed
and the Built paragraph logs every row's medians, ratios, machine and rounds; (3) a test reuses a
destroyed hit-relevant body's slot inside the window and finds the old handle in a view and the new
one live; (4) the text on a projectile batch's order says the key is measured from the grid's anchor,
the one accepted exception to "no `f32` outside a region frame", because it orders a batch and never
sets a result; (5) PHYS-52 is filed (moves at a seam allocate nothing; done before the P4 gate,
nothing waits on it); (6) the region rewind and seam-move rows on the reference machine are carried to
VER-20, and the cost of a view at 150 players to NETC-10.

## 2. VEH-02: recut to depend on VEH-01 only

VEH-D1 makes a vehicle one chassis body with wheels as queries and rejects jointed wheels, so the P4
vehicles need no D6 joints, and the public API already has what they use (explicit mass properties,
impulses at a point, velocities, sweeps, batch rays, `Ccd::Swept`, impact events, filtered snapshots,
`step_subset`). No package from VEH-02 to VEH-13 needs PHYS-10 or PHYS-11 to be correct.

| WP | Depends on | Why |
|---|---|---|
| VEH-02 | VEH-01 | above |
| VEH-04 | VEH-01 | tyre curves are pure functions |
| VEH-05 | VEH-03, VEH-04 | keeps the wheel contacts it needs |
| VEH-08 | VEH-05, NETC-03, PHYS-06e | `step_subset` on a grid world comes with PHYS-06e |
| VEH-14 | VEH-13, PHYS-11 | off-road articulation is the first real need for in-house joints |

The backend risk is acceptable: tyres, suspension and drivetrain are the engine's own pure step, and
the backend only integrates the chassis and resolves its contacts. Conditions:

1. No vehicle code, test or description mentions the backend or works around it.
2. Gates before PHYS-11 are analytic or plausibility ranges; feel goldens recorded on rapier are
   marked provisional.
3. PHYS-11 also runs the whole vehicle suite on both backends and records the feel goldens again. The
   default backend does not change until a person approves the feel; handling feel is never delegated.
4. VEH-08 reports its own step cost apart from the physics share. PHYS-10 owns the `step_subset`
   share; a miss there is logged, not hidden.
5. VEH-03 tests an 80 m/s chassis against a 10 cm pole on the current backend; if it tunnels, it is
   filed against physics.
6. There is no angular-impulse call: use a pair of opposed impulses, or add `apply_angular_impulse`
   as a small reviewed API change when VEH-10 needs it.

## 3. PHYS-12 and PHYS-13: split

| WP | Size | Depends on | Scope |
|---|---|---|---|
| PHYS-12a | L | — | XPBD cloth: `ClothSim` as the spec sketches it; the caller supplies wind and colliders and takes plain mesh data. `bench_cloth_40`, determinism, the cloth gallery golden |
| PHYS-12b | M | PHYS-05 | Ragdoll drives: `set_ragdoll_drive_targets` and blend-out poses on the current backend; pose-tracking tolerances, not goldens. If rapier's motors fail determinism, it folds into 12c |
| PHYS-12c | M | PHYS-11, PHYS-12b | Ragdolls on the in-house solver: same API, pile stability. PHYS-11, because the spec builds ragdolls from D6 joints |
| PHYS-13a | L | PHYS-06e | Destruction bulk API: `replace_static_with_compound`, `detach_children`, pooled bulk create and remove, freeze and unfreeze by count; works when the static is one part of a cell's batch |
| PHYS-13b | M | PHYS-13a, PHYS-10 | Debris at scale: `bench_debris_20k` and debris LOD on the in-house solver |

Dependents: ANIM-12 on PHYS-12b; CHAR-11 also on PHYS-12a (it reads `ClothSim`); DEST-04 on PHYS-13a;
PHYS-14 on PHYS-13b. Any step-time trigger for debris LOD is client-only and cosmetic; authoritative
freezing uses counts.

## 4. PHYS-09: split

- **PHYS-09a**, the pure kernel (L, no dependency): GJK, EPA, SAT, analytic pairs, clipping and
  manifold reduction with feature ids. parry3d is not the only oracle (`capsule_pair.rs` records its
  EPA giving normals up to 90° wrong): closed forms where they exist, an `f64` reference elsewhere,
  parry within a stated tolerance with each disagreement listed and judged. Every convex pair,
  cylinders and hulls included, at 1 km local offsets and in degenerate and parallel cases. It takes a
  prediction distance, uses only `euc_math::det`, allocates nothing, has no parry type in its
  interface, and stays crate-private. The mover and queries do not switch over in any 09 package.
- **PHYS-09b**, the midphase (L, on 09a): triangle mesh, height field and compound, with internal
  edges and feature ids that stay stable across ticks.
- **PHYS-09c**, detection in the step (L, on PHYS-06e, 09a, 09b): behind an internal switch for tests
  and A/B runs, not `physics.backend: engine`; `rapier` stays the only live value until PHYS-10 and
  PHYS-11 land.
- The `MPSN` version 3 section moves to PHYS-10, whose warm-start impulses it needs; the number stays
  reserved. PHYS-10 depends on PHYS-09c and is split before it starts.

Not decided here: reference-machine runs, handling feel, and the final backend switch.
