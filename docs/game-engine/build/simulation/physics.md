# Physics build spec (`euc_physics`)

| | |
|---|---|
| Module spec | [simulation/physics.md](../../modules/simulation/physics.md) |
| Crates | `euc_physics` (L2, over rapier3d 0.36); `euc_physics_cook` and `euc_physics_simd` are specified, not built |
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
- **Missing:** regions and seams, moving a live world's origin, `RewindBuffer` and `step_subset`,
  cooking, the binary snapshot format and filter, D6 joints, island and BVH debug draw, allocation-free
  queries, Morton-ordered batch rays, cloth, vehicle and destruction hooks, most of the agent
  surface. `physics.backend` defaults to `rapier`, the only backend built. Settings: 16 keys, 8 live.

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
| P3a | L | APIPE-04 | todo |

**Goal.** `euc_physics_cook` cooks convex decompositions, trimesh BVHs and height fields as
asset-pipeline processors with budgets (hull count, triangle count, mass ratios) that reject bad
colliders.

**Tests.** Deterministic cook hash; random-bytes robustness on the loader; budget rejection tests.

**Done when.** `cargo test -p euc_physics -p euc_physics_cook`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** New crate in `LAYERS`; cooked data loads without rapier types in the format.

### PHYS-05 Ragdoll builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** A ragdoll built from a skeleton and a capsule-per-bone profile with joint limits, spawned
from a pose with the pose's velocities, for deaths and knockdowns.

**Tests.** The ragdoll pile stability test (20 ragdolls settle within N s); `ragdoll_matches_pose_at_spawn`.

**Done when.** `cargo test -p euc_physics -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Ragdolls are cosmetic or authoritative per game choice; the builder does not decide.

### PHYS-07 Binary snapshots and snapshot filters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | todo |

**Goal.** `PhysicsSnapshot` has a versioned binary format and a filter (only bodies a rollback needs),
for prediction's rollback budget.

**Tests.** Round trip; filtered restore and resimulate bit-identical for the filtered bodies; restore
budget row.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Hostile bytes never panic.

### PHYS-08 Rewind buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | PHYS-07 | todo |

**Goal.** A `RewindBuffer` keeps hitbox poses for up to 250 ms, and `step_subset` steps chosen bodies,
so the server checks hit claims where targets were (lag compensation).

**Read first.** Prediction and lag compensation spec's server rewind section.

**Tests.** `rewind_query_hits_past_position`; memory and time budget rows at 16 clients.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Rewind never mutates the live world.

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
