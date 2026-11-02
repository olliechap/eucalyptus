# Physics build spec (`euc_physics`)

| | |
|---|---|
| Module spec | [simulation/physics.md](../../modules/simulation/physics.md) |
| Crates | `euc_physics` (L2, over rapier3d 0.36); `euc_physics_format` and `euc_physics_cook` (L0, PHYS-04); `euc_physics_simd` is specified, not built |
| Level now | v1 |
| Next level | v1 gaps (M1), projectiles, cooking and ragdolls for the 3D slice (P3a), rewind for netcode (P3b), in-house v2 (P4 to P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 5,851 lines, 27 tests plus determinism tests. `PhysicsWorld` over rapier with enhanced
  determinism, fixed tick and substeps; all common shapes, sensors, tags, material table, 64 layers,
  breakable joints, ordered `CollisionEvent`s; `SceneQuery` snapshots (rays, batch rays on jobs,
  sweeps, overlaps, closest point); `move_and_slide`; `BodyMove` for riding platforms;
  `PhysicsPlugin` ECS sync; one `f64` origin per world; bit-identical snapshots and replays across
  worker counts. `physics.max_active_bodies` is enforced; `debug_draw` and `debug_ray` add
  collider, contact and query lines to `DebugDraw`; `physics_stats`, `physics_raycast`,
  `physics_snapshot` and `physics_spawn_test_body` in the engine MCP server (PHYS-01, review).
  Triangle meshes carry a material per triangle, reported by ray, sweep and triangle queries
  (PHYS-02, review).
- Body-state snapshots with a filter (all, moving, or listed bodies) and the versioned binary
  `MPSN` format, read without panics; filtered restore leaves other bodies alone. Bit-exact for
  kinematic bodies and bodies out of contact; awake bodies in contact drift about a millimetre,
  and the full `snapshot()` is the bit-exact path. Take and restore in memory is about 0.32 ms
  for 2,000 bodies on a cloud VM, over the 0.1 ms row (PHYS-07, done).
- A `RewindBuffer` of hit-relevant collider poses for `physics.rewind_ticks` ticks, with removed
  hit-relevant cover, and owned `RewoundView`s at a past view time over an interval tree built when
  first viewed; never touches the live world. About 0.96 MB at 16 clients; the rewind ray rows are
  missed on a cloud VM (PHYS-08, review).
- **Missing:** regions and seams, moving a live world's origin, `step_subset` (PHYS-18),
  cooking, the contact cache in body-state snapshots, D6 joints, island and BVH debug draw, allocation-free
  queries, Morton-ordered batch rays, cloth, vehicle and destruction hooks, most of the agent
  surface. `physics.backend` defaults to `rapier`, the only backend built. Settings: 23 keys, 17 live.

## Work packages

### PHYS-01 Settings fix, debug draw and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `physics.backend` defaults to `rapier` (the value the build uses) with `engine` documented
as later; `physics.max_active_bodies` is enforced; debug draw shows colliders, contacts and queries
through `DebugDraw`; `physics.*` tools read stats, cast rays and dump a snapshot.

**Tests.** `max_active_bodies_refuses_extra_with_error`; debug draw line counts on a fixture scene;
contract tests.

**Settings.** `physics.max_active_bodies` live; `physics.backend` default changed in the settings file.

**Done when.** `cargo test -p euc_physics -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Changing a setting default is noted in the PR for a person.

### PHYS-02 Per-triangle physical materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Triangle-mesh colliders carry a material per triangle, and hits report it, so one level mesh
has concrete, metal and glass for footsteps and impacts.

**Read first.** `src/types.rs` (`MaterialTable`, `SurfaceType`), `src/query.rs` (`RayHit::feature`).

**Tests.** `ray_hit_reports_triangle_material`; `sweep_hit_reports_triangle_material`; determinism
tests unchanged.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Meshes without per-triangle data keep one material at no extra cost.

### PHYS-03 Batched projectile sweeps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Fast projectiles (and hitscan with travel) sweep through the query snapshot in batches each
tick with no tunnelling, results in input order, Morton-ordered internally.

**API.** `SceneQuery::sweep_projectiles(&self, batch: &[Projectile], filter: &QueryFilter, out: &mut Vec<Option<SweepHit>>)`
with `Projectile { from: WorldPos, velocity: Vec3, radius: f32, dt: f32 }`.

**Tests.** The tunnelling suite (thin walls at 1,000 m/s); batch equals serial; budget row.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** No allocation in the batch path after warm-up.

### PHYS-04 Collider cooking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | review |

**Goal.** Two new L0 crates: `euc_physics_format` owns the `.mphys` cooked collider format and
`euc_physics_cook` cooks convex hulls, V-HACD decompositions, triangle meshes and height fields
into it, with budgets (hull count, hull vertices, triangle count, part volume ratios) that reject
bad colliders.

**Decision.** `reviews/phys04-collider-cooking-decision.md` (delegated review, 2026-10-26): layers,
manifests, `deny.toml`, the parry3d pin, the merge and vertex-limit steps, the format, the API and
the determinism classes. Its sections 3 to 6 are binding.

**Read first.** The decision record; this module spec's "Data formats and schemas" and
"Determinism"; `euc_physics/src/convert.rs` (how shapes reach rapier);
`euc_audio_codec` (the L0 codec pattern and `host_math_fingerprint`).

**Steps.**
1. `layers.ron`, `engine/Cargo.toml`, `deny.toml` exactly as the record's 3.5 to 3.7 say.
2. `euc_physics_format`: header, payloads, `encode`/`decode`/`read_header`, canonical form, limits.
3. `euc_physics_cook`: inputs, validity checks, `cook_trimesh` and `cook_heightfield` (Strict),
   `cook_convex` with `ConvexMode::Hull` and `ConvexMode::Decompose` over parry's V-HACD, then the
   merge, sliver absorption and vertex limit (record 4.3), budgets, fingerprints.
4. `engine/licence_texts/parry3d.txt` with the Apache-2.0 text and the V-HACD BSD-3 notice.
5. The cook settings rows (record section 8), not live.
6. Spec, build spec and `progress.md` edits from the record's section 9.

**Tests.** The record's section 10, format and cook groups.

**Settings.** Seven `physics.cook_*` rows, no `live` (record section 8).

**Done when.** `cargo test -p euc_physics_format -p euc_physics_cook`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- check-settings`; `cargo deny check` if installed; `cargo run -p xtask -- ci`.

**Review.** `euc_physics_format` has no parry or rapier dependency (`cargo tree -p euc_physics_format`);
no parry type in either crate's public API; `parry3d` pinned `=0.31.1` with `enhanced-determinism`
and without `parallel`/`simd8`; the merge holds the hull budget where parry alone exceeds it; the
notice file carries Mamou's text verbatim.

### PHYS-05 Ragdoll builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** A ragdoll built from a skeleton and a capsule-per-bone profile with joint limits, spawned
from a pose with the pose's velocities, for deaths and knockdowns.

**Tests.** The ragdoll pile stability test (20 ragdolls settle within N s); `ragdoll_matches_pose_at_spawn`.

**Done when.** `cargo test -p euc_physics -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Ragdolls are cosmetic or authoritative per game choice; the builder does not decide.


### PHYS-16 Load cooked colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PHYS-04 | review |

**Goal.** `ShapeRef::Cooked` puts `.mphys` shapes in a world without rebuilding hulls, and colliders
that use one cooked shape share one backend shape.

**API.** `pub struct CookedShapeRef` (holds the decoded `CookedShape` and its bytes behind an `Arc`,
equality and hash by content hash; serde writes and reads the `.mphys` bytes);
`CookedShapeRef::decode(bytes: &[u8]) -> Result<CookedShapeRef, PhysicsError>`;
`CookedShapeRef::hash(&self) -> [u8; 32]`; `ShapeRef::Cooked(CookedShapeRef)`.

**Steps.** Convex → `SharedShape::convex_mesh` (no quickhull at load); Compound → a compound of those
at identity; TriMesh → `trimesh` with cooked triangle materials when the collider gives none
(PHYS-02); HeightField → dequantised heights, holes as removed cells. `PhysicsWorld` keeps one
backend shape per content hash (`BTreeMap`), shared by every collider using it.

**Tests.** `cooked_convex_loads_without_hull_recompute`, `cooked_compound_ray_hits_each_part`,
`cooked_trimesh_reports_cooked_materials`, `cooked_heightfield_matches_source_within_half_step`,
`identical_cooked_shapes_share_one_backend_shape`, `hostile_cooked_bytes_are_an_error`; the
determinism tests also run one scene of cooked shapes across 0, 1, 2 and 4 workers.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** `euc_physics` depends on `euc_physics_format`, never on `euc_physics_cook`; no
allocation added to the step.
### PHYS-07 Binary snapshots and snapshot filters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** `PhysicsSnapshot` has a versioned binary format and a filter (only bodies a rollback needs),
for prediction's rollback budget.

**Tests.** Round trip; filtered restore and resimulate bit-identical for the filtered bodies; restore
budget row.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Hostile bytes never panic.

Still open: person check — `bench_snapshot_restore` (in-memory) on the reference machine against
0.1 ms / 0.2 ms; a miss is the v1→v2 trigger in the spec's evolution path, or a budget change
Ollie approves.

**Done.** Marked done on Ollie's instruction of 2026-11-02 ("Sign them off then."), which signed off
the P3b work packages waiting at `review`. Every dependency is `done`.

### PHYS-08 Rewind buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PHYS-07 | review |

**Goal.** A `RewindBuffer` keeps the poses of hit-relevant colliders for up to 250 ms, and removed hit-relevant cover with its removal tick, so the server checks hit claims against where targets and cover were (lag compensation), without touching the live world.

**Read first.** Prediction and lag compensation spec's server rewind section.
`reviews/phys08-expansion-review.md`.

**Tests.** `rewind_query_hits_past_position`; memory and time budget rows at 16 clients.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Rewind never mutates the live world.

**Built.** `PhysicsWorldDesc::rewind_ticks` and `rewind_max_colliders` read the two settings, now
live. The world records a slot after each step and restore from a `hit_index` of hit-relevant
colliders on moving bodies, into a ring that reuses its slots, with shapes and query data once per
collider in a side table; a teleport or restore marks a jump that is never interpolated across.
Removed or moved hit-relevant statics, destroyed bodies and detached colliders stay as cover until
their removal tick leaves the window. `view_at` returns an owned `RewoundView` over the live static
tree and one coarse tree per slot interval (a leaf per body, bounds over the whole interval), built
lazily and shared; `pose_at` and `rewound_batch_raycast` use it. Tests: 20 in `tests/rewind.rs`,
including memory (about 0.96 MB at 16 × 20 × 33 with every tree built) and rewind on or off giving
the same `state_hash`. Benches, cloud VM, release: `bench_rewind_record_16` about 0.06 ms,
`bench_rewind_rays_16` about 0.35 ms with the step (row 0.1 ms), `bench_rewind_rays` about 0.41 ms
(row 0.15 ms). **Still open:** both ray rows; a view builds every collider's entry, and building
only the entries a query touches is the likely fix. The reference-machine run is a person check.

### PHYS-18 Subset step for prediction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-07 | todo |

**Goal.** `PhysicsWorld::step_subset` steps one tick in which only the listed dynamic bodies move,
against statics and kinematic proxies, so client prediction re-simulates its predicted bodies.

**Read first.** Physics spec: API sketch, Determinism, Snapshots. Prediction spec: Prediction and
reconciliation. `reviews/phys08-expansion-review.md`, Q2.

**API.** `pub fn step_subset(&mut self, jobs: &JobSystem, dt: f64, bodies: &[BodyHandle]) -> Result<(), PhysicsError>;`

**Steps.** v1 swaps each unlisted dynamic body to kinematic for the tick and back (conditions S1 to
S8 of the review). Kinematic bodies move to their targets as in `step`. No joint breaks, no rewind
slot, events only for pairs with a listed body. The in-house backend (PHYS-09/10) replaces the swap.

**Tests.** S1 to S8 of the review, each named; deterministic across two runs and 0, 1, 2, 4 workers.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Unlisted bodies come back byte-identical in MPSN; no false contact or trigger events;
full-snapshot rollback stays bit-exact; `bench_step_subset` reported against `bench_resim_window`.

### PHYS-17 Snapshot and restore cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-07 | review |

**Goal.** Body-state snapshots meet the rollback row (2,000 bodies in 0.1 ms, 0.2 ms hard): read
`MPSN` in one pass, write without cloning `BodyStates`, `_into` variants that reuse the caller's
buffers, take states by walking the backend's body arena instead of `BTreeMap` lookups, and restore
with as few backend setters as possible.

**Tests.** The existing snapshot tests stay green; `bench_snapshot_restore` on the reference machine,
reported with `bench_full_snapshot_restore` (the bit-exact path `RollbackSession` uses).

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** No change to the `MPSN` bytes; no allocation per body on the in-memory path.

**Built.** `PhysicsWorld::snapshot_filtered_into`, `PhysicsSnapshot::to_bytes_into`,
`read_bytes` and `bodies_into` reuse the caller's buffers (an empty `PhysicsSnapshot::default()`
to start); the allocating calls go through them. `All` and `Moving` take states by walking the
backend's body arena beside the body metadata, both in handle order, and the move map beside them,
so no body costs a map lookup; `Only` still looks its handles up. The reader fills the bodies in one
pass over the bytes, with no array per field, and the writer reserves the exact size and writes a
body-state snapshot without cloning it. A restore checks, then sets, by walking the metadata over
the snapshot's handle span; the move map is touched only for kinematic bodies, and the backend's
setters already skip unchanged values. `bench_snapshot_restore` measures a rollback: it takes this
tick's states and restores another tick's, so every setter writes. On a 4-vCPU cloud VM in release,
with `EUC_VERIFY_PERF_SAMPLES=301` over three runs: `bench_snapshot_restore` 0.136 to 0.143 ms (about
0.35 ms on main), over the 0.1 ms row and under the 0.2 ms hard limit on that VM;
`bench_snapshot_restore_bytes`, the same two states through reused byte buffers, 0.50 to 0.74 ms
(about 0.7 ms before); `bench_full_snapshot_restore` 1.05 to 1.15 ms (it clones the whole backend
state, which this WP leaves alone). The rest of the changed-state cost is mostly `set_position`'s
world mass-property update, which is backend work for PHYS-09. Tests:
`the_binary_format_is_unchanged` (hand-written `MPSN` bytes, which the PHYS-07 code also reads and
writes back unchanged), `into_variants_match_and_refuse_cleanly` and
`snapshot_filtered_into_reuses_its_buffers`. Still open: the person check on the reference machine
that PHYS-07 left.

### PHYS-06 Regions, seams and origin moves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | PHYS-04, WPART-01 | todo |

**Scope.** In-house region islands on a 2 km grid, streamed static BVH subtrees, seams, moving a live
world's origin; terrain's height-field colliders stream per tile. Gate: seam property test; cell
insert budget.

**Spec.** Task slicing step 10.

### PHYS-09 In-house narrowphase

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | PHYS-06 | todo |

**Scope.** GJK, EPA, SAT, specialised pairs and manifolds. Gate: shape-matrix tests against `parry3d`.
Manifold warm-start state exportable into an optional `MPSN` section (format version 2), so a
body-state restore is bit-exact in contact and independent of the world's state at restore; a
version 2 reader still reads version 1.

**Spec.** Task slicing step 11.

### PHYS-10 TGS solver

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | PHYS-09 | todo |

**Scope.** Scalar TGS soft-step solver, then SIMD in `euc_physics_simd` (allowed `unsafe`). Gate:
stability suite; Miri on the scalar path; scalar and SIMD bit-identical in deterministic mode.

**Spec.** Task slicing step 12.

### PHYS-11 Swept CCD and D6 joints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-10 | todo |

**Scope.** Speculative and swept CCD in the in-house solver; D6 joints for vehicles and props.

**Spec.** Task slicing step 13.

### PHYS-12 Cloth and v2 ragdolls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | PHYS-10 | todo |

**Scope.** XPBD cloth and ragdolls on the in-house solver. Gate: cloth gallery golden, perf.

**Spec.** Task slicing step 14.

### PHYS-13 Destruction bulk APIs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-10 | todo |

**Scope.** Compound swaps and bulk debris creation and removal for destruction; debris LOD.

**Spec.** Evolution path v2.

### PHYS-14 v3: articulations and shard handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | PHYS-13 | todo |

**Scope.** Reduced-coordinate articulations, GPU cosmetic debris, cross-shard body handoff,
cross-platform deterministic rollback.

**Spec.** Evolution path v3.

### PHYS-15 Move the `physics_*` agent surface into `euc_physics`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | review |

**Scope.** The `physics_*` tools live in `euc_engine_mcp/src/physics.rs` today. Move them into `euc_physics`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. Deterministic mode stays bit-identical across worker counts; every WP keeps the determinism tests.
2. rapier types never appear in the public API or in cooked formats.
3. Queries run on snapshots and never block the step.
4. `unsafe` only in `euc_physics_simd`.
5. `euc_physics` never depends on `euc_physics_cook`; cooked data reaches it as `.mphys` bytes.
