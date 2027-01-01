# Physics build spec (`euc_physics`)

| | |
|---|---|
| Module spec | [simulation/physics.md](../../modules/simulation/physics.md) |
| Crates | `euc_physics` (L2, over rapier3d 0.36); `euc_physics_format` and `euc_physics_cook` (L0, PHYS-04); `euc_physics_simd` was specified and is not needed (PHYS-10d) |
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
  `physics_snapshot` and `physics_spawn_test_body` in the engine MCP server (PHYS-01, done).
  Triangle meshes carry a material per triangle, reported by ray, sweep and triangle queries
  (PHYS-02, done).
- Body-state snapshots with a filter (all, moving, or listed bodies) and the versioned binary
  `MPSN` format, read without panics; filtered restore leaves other bodies alone. Bit-exact for
  kinematic bodies and bodies out of contact; awake bodies in contact drift about a millimetre,
  and the full `snapshot()` is the bit-exact path. Take and restore in memory is about 0.32 ms
  for 2,000 bodies on a cloud VM, over the 0.1 ms row (PHYS-07, done).
- A `RewindBuffer` of hit-relevant collider poses for `physics.rewind_ticks` ticks, with removed
  hit-relevant cover, and owned `RewoundView`s at a past view time over an interval tree built when
  first viewed; never touches the live world. About 0.98 MB at 16 clients; the rewind ray rows are
  missed on a cloud VM, and PHYS-19 owns them (PHYS-08, done).
- `step_subset` steps only listed dynamic bodies, holding reachable and awake unlisted ones (closed
  over contacts and joints) as kinematic proxies whose MPSN state is written back; a proxy that was
  asleep wakes on the next step. Events only for listed pairs, no joint breaks. 32 calls among 300
  sleeping bodies take about 0.75 ms; rapier steps every awake body (PHYS-18, done).
- Region grid with bodies, joints, queries and rewind across edges (PHYS-06a, PHYS-06b, done;
  PHYS-06d, PHYS-06e, done).
- Cloth: `ClothSim`, XPBD, stepped by the caller after the rigid step (PHYS-12a, done).
- Ragdoll drives and a local pose to blend out of, on any world (PHYS-12b, done).
- Ragdolls on the in-house step, whose joints nearly always hold their limits within 0.05 rad (PHYS-12c, done).
- Static colliders stream with world partition's cells (PHYS-06c, review).
- **Missing:** cooking, island and BVH debug draw, allocation-free
  queries, Morton-ordered batch rays, soft bodies, vehicle and destruction hooks, most of the agent
  surface. `physics.backend` defaults to `engine`, the in-house step (PHYS-11c, PHYS-74), whose body-state snapshots have contacts too. Settings: 24 keys, 22 live.

## Work packages

### PHYS-01 Settings fix, debug draw and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `physics.backend` defaults to `rapier` (the value the build uses) with `engine` documented
as later; `physics.max_active_bodies` is enforced; debug draw shows colliders, contacts and queries
through `DebugDraw`; `physics.*` tools read stats, cast rays and dump a snapshot.

**Tests.** `max_active_bodies_refuses_extra_with_error`; debug draw line counts on a fixture scene;
contract tests.

**Settings.** `physics.max_active_bodies` live; `physics.backend` default changed in the settings file.

**Done when.** `cargo test -p euc_physics -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Changing a setting default is noted in the PR for a person.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the `physics.backend` default change (engine to rapier) noted in 14d90fb5 and accepted (`reviews/done-sweep/batch16-ruling-b.md` B8).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-b.md` B8, with its person check made (delegated); record `reviews/done-sweep/PHYS-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### PHYS-02 Per-triangle physical materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Triangle-mesh colliders carry a material per triangle, and hits report it, so one level mesh
has concrete, metal and glass for footsteps and impacts.

**Read first.** `src/types.rs` (`MaterialTable`, `SurfaceType`), `src/query.rs` (`RayHit::feature`).

**Tests.** `ray_hit_reports_triangle_material`; `sweep_hit_reports_triangle_material`; determinism
tests unchanged.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Meshes without per-triangle data keep one material at no extra cost.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A7 (sample, passed); record `reviews/done-sweep/PHYS-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-03 Batched projectile sweeps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Fast projectiles (and hitscan with travel) sweep through the query snapshot in batches each
tick with no tunnelling, results in input order, Morton-ordered internally.

**API.** `SceneQuery::sweep_projectiles(&self, batch: &[Projectile], filter: &QueryFilter, out: &mut Vec<Option<SweepHit>>)`
with `Projectile { from: WorldPos, velocity: Vec3, radius: f32, dt: f32 }`.

**Tests.** The tunnelling suite (thin walls at 1,000 m/s); batch equals serial; budget row.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** No allocation in the batch path after warm-up.

Still open:
- Carried to PHYS-36 (delegated review, Decision Maker, 2026-11-20): `bench_projectile_sweeps` measures about 24 ms on the 4-vCPU CI machine, against 0.5 ms (hard limit 1.0 ms). Since its baseline landed (reviews/budgets-pr305-review.md), the nightly perf gate reports the miss.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B10; record `reviews/done-sweep/PHYS-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-04 Collider cooking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-1.md` C1 to C8, with the architect's sign-off (in the decision record) for the `layers.ron` rows and edge and the licence-owner's (delegated) for parry3d and its V-HACD notice; conformance record `reviews/done-sweep/PHYS-04.md` against `reviews/phys04-collider-cooking-decision.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok")., with the canonical-host golden run and the dependency trees in `ci-logs/done-sweep/extra-conf.log`). Every dependency is `done`.

Accepted deviation (delegated review, Decision Maker, 2026-11-20, `reviews/done-sweep/conformance-ruling-1.md` C4):
slivers are absorbed before the merge, into a part whose box touches theirs within `hull_tolerance` ×
the mesh's diagonal; a sliver touching nothing is refused as `min_part_volume_fraction`.

- Person check (delegated, Decision Maker, 2026-11-20, `reviews/done-sweep/conformance-ruling-1.md` C7):
  decision 9.4's README sentence, approved with corrected wording (the draft no longer matched
  `layers.ron`), added under the §5 layer table, with the §6 tree line naming `euc_physics_format`.
  The owner may overturn the wording.

### PHYS-05 Ragdoll builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** A ragdoll built from a skeleton and a capsule-per-bone profile with joint limits, spawned
from a pose with the pose's velocities, for deaths and knockdowns.

**Tests.** The ragdoll pile stability test (20 ragdolls settle within N s); `ragdoll_matches_pose_at_spawn`.

**Done when.** `cargo test -p euc_physics -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Ragdolls are cosmetic or authoritative per game choice; the builder does not decide.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6 and B7, with PHYS-40 filed; record `reviews/done-sweep/PHYS-05.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### PHYS-16 Load cooked colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | PHYS-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B5 (a full read); record `reviews/done-sweep/PHYS-16.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.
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
| P3b | L | PHYS-07 | done |

**Goal.** A `RewindBuffer` keeps the poses of hit-relevant colliders for up to 250 ms, and removed hit-relevant cover with its removal tick, so the server checks hit claims against where targets and cover were (lag compensation), without touching the live world.

**Read first.** Prediction and lag compensation spec's server rewind section.
`reviews/phys08-expansion-review.md`; `reviews/phys08-pr298-review.md`.

**API.** `MAX_REWIND_TICKS: u16 = 64` is the bound `validate` and the tests share.

```rust
pub struct PhysicsWorldDesc {
    // existing fields ...
    /// Ticks of history kept; 0 turns rewind off. `physics.rewind_ticks`.
    pub rewind_ticks: u16,
    /// Most hit-relevant colliders per slot, and most removed-cover records. `physics.rewind_max_colliders`.
    pub rewind_max_colliders: u32,
}

impl PhysicsWorld {
    pub fn rewind(&self) -> Option<&RewindBuffer>;
}

pub struct RewindBuffer { /* ring, side table, removed cover, interval trees */ }
impl RewindBuffer {
    pub fn oldest_tick(&self) -> u64;
    pub fn newest_tick(&self) -> u64;
    pub fn stats(&self) -> RewindStats;
    pub fn pose_at(&self, collider: ColliderHandle, view_time: TickTime) -> Option<(WorldPos, Quat)>;
    pub fn view_at(&self, statics: &SceneQuery, view_time: TickTime) -> Result<RewoundView, PhysicsError>;
    pub fn rewound_batch_raycast(&self, jobs: &JobSystem, statics: &SceneQuery, view_time: TickTime,
                                 rays: &[Ray], filter: &QueryFilter, out: &mut [Option<RayHit>])
        -> Result<(), PhysicsError>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RewindStats {
    pub slots: u32,
    pub colliders: u32,       // in the newest slot
    pub removed_cover: u32,
    pub dropped: u64,         // since creation
    pub memory_bytes: usize,  // slot buffers, side table, removed cover, cached trees (capacity, not length)
}

#[derive(Clone)]
pub struct RewoundView { /* SceneQuery (live static Arc + rewound tree), view time */ }
impl RewoundView { pub fn view_time(&self) -> TickTime; }
impl std::ops::Deref for RewoundView { type Target = SceneQuery; }

// PhysicsError gains:
// #[error("rewind time {requested:?} outside window [{oldest}, {newest}]")]
// RewindOutOfRange { requested: TickTime, oldest: u64, newest: u64 },
```

**Steps.**
- The buffer keeps one tree per interval `[t, t+1]` between consecutive slots. Each leaf's bounds are the box around the segment from the collider's centre at `t` to its centre at `t+1`, grown by the radius of the shape's bounding sphere about its local origin. That holds the collider at every fraction, whatever it rotates by. A collider in only one of the two slots uses that slot's bounds. The tree is built the first time a view needs that interval and is then shared by every view in it (`OnceLock` in the slot, safe under concurrent `view_at`). It is dropped when either slot is overwritten or trimmed. Each interval is built at most once, so the amortised cost is at most one tree build per tick, off the step. A view only interpolates poses: it never builds a tree over the hitboxes. Removed cover either joins the interval trees, which are then dropped whenever cover is removed, or forms its own small tree. Either way, a removal never makes a view rebuild the hitbox tree. Each leaf bounds one body's recorded colliders (or one removed cover), and a query tests each collider's own bounds inside a leaf it reaches.
- A view time is valid iff its fraction is finite and in `[0, 1)`, `oldest_tick() <= tick`, and either
  `tick < newest_tick()` or `tick == newest_tick()` with fraction 0; anything else is
  `RewindOutOfRange`. Translation interpolates linearly in the local `f32` frame; rotation by a
  shortest-arc slerp on `euc_math::det`, with normalised lerp below a small angle. A collider only in
  the earlier slot keeps that pose; one only in the later slot is absent until its tick. Slots are
  keyed by the full handle. A teleport or restore marks a jump, never interpolated across.
- The buffer lives outside `State`. Slot t holds the poses after step t, and the window is always
  contiguous. A restore to T drops newer slots, clears the ring without a slot at T − 1, records T
  from the restored world, and drops cover whose removal the restore undid: a removal after T whose
  collider the restore brought back (every one for a full restore; for a body-state restore, those of
  restored bodies whose collider exists). Side-table records of colliders not in the newest remaining
  slot and seen at or after T are forgotten, so a handle reused after a restore gets its own record.
  Each removed-cover record holds `[since, removed_at)`, so a static moved twice has one pose per
  view time. `step_subset` and `teleport_body` never record.
- Recording reads a `hit_index` kept in `State` on attach, detach and destroy, publishes no query and
  allocates nothing per tick in steady state. Over budget, a slot keeps the lowest handles and counts
  the rest in `RewindStats::dropped`; removed cover has the same cap. No gauge.

**Tests.** The draft's list with R9's changes: each R3 rule (teleport discontinuity, handle reuse,
NaN and out-of-range fractions); window contiguity and the empty buffer; restore dropping newer
slots, recording T again and dropping cover whose removal it undid; removed cover at R − 1 + 0.5 and
R, a teleported hit-relevant static, a static teleported twice, a detach to dynamic with no gap; a
handle reused after a restore; views at slot times matching the query published then; concurrent
views and 0, 1, 2 and 4 workers; the `Send + Sync + 'static` assertion; memory under 1 MiB
(1,048,576 B) at 16 × 20 × 33 with every tree built, unchanged over 100 steady ticks, and removed
cover counted. Benches `bench_rewind_record_16` (with `_off`), `bench_rewind_rays_16` and
`bench_rewind_rays` (with `_serial`), reported, not baselined.

**Settings.** `physics.rewind_ticks` and `physics.rewind_max_colliders`, live, clamped to 0–64 and
256–16384.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Rewind never mutates the live world.

**Built.** `PhysicsWorldDesc::rewind_ticks` and `rewind_max_colliders` read the two settings. The
world records a slot after each step and restore from the `hit_index` into a ring that reuses its
slots, with shapes and query data once per collider in a side table. `view_at` returns an owned
`RewoundView` over the live static tree and the interval's shared tree; `pose_at` and
`rewound_batch_raycast` use it. Tests: 25 in `tests/rewind.rs`; memory is about 0.98 MB at 16 × 20 ×
33 with every tree built, and rewind on or off gives the same `state_hash`. Benches on a 4-vCPU cloud
VM, release, turning hitboxes, two runs of 51 samples: `bench_rewind_record_16` 0.06–0.11 ms (rewind
off 0.05–0.07 ms); `bench_rewind_rays_16` (lag compensation alone: the new interval tree, 16 views
and 40 rays) 0.27–0.48 ms against the 0.1 ms row, mostly the 16 views; `bench_rewind_rays` on 4
workers 0.32–0.50 ms and serial 0.35–0.38 ms against 0.15 ms, mostly the rays at 150 players.

Still open:
- `bench_rewind_rays_16` and `bench_rewind_rays` miss their rows on the cloud VM; PHYS-19 owns both
  rows and the reference-machine run, so PHYS-08 carries no person check of its own.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the PHYS-08 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-18 Subset step for prediction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-07 | done |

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

**Built.** `step_subset` checks the list, then chooses proxies from current body poses: every
unlisted dynamic body in rapier's awake set, every sleeping one a listed or moving kinematic body can reach this
tick, and every one sharing a contact pair or joint with those, closed over contacts and joints; a
debug assertion checks that the bodies left alone stay asleep. Each proxy is held as a kinematic
body with its pairs kept active, then its type, CCD, active types and MPSN state are written back;
a proxy that was asleep wakes on the next step, with its resting contacts in the impact memory.
Kinematic bodies follow their targets; events are only those of listed pairs, sleep and wake only
for listed bodies; no joint breaks, no rewind slot. Tests: 19 in `tests/step_subset.rs`. On a
4-vCPU cloud VM in release, `bench_step_subset_quiet` about 0.72–0.78 ms (the physics figure read
against `bench_resim_window`'s 0.8 ms) and the stress `bench_step_subset` about 6.5–6.8 ms.

Still open:
- The stress bench is far over `bench_resim_window` because rapier steps every awake body. On the in-house step
  (PHYS-10e, off by default) it takes 0.85 ms.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): `bench_step_subset` and `bench_step_subset_quiet` on the reference machine.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the PHYS-18 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-19 Rewind view cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-08 | done |

**Goal.** Rewound hit checks meet the 16-client lag-compensation row: one server tick of 16 views
and 40 rays in ≤ 0.1 ms, with no change to results, the API or the 1 MiB memory pin.

**Read first.** Physics spec: Rewind for lag compensation. `reviews/phys08-pr298-review.md`, Bench
ruling. Prediction and lag compensation spec: Lag compensation on the server, budget table.

**Change.**
- A view no longer materialises every entry. It interpolates a member only when a query reaches it:
  test the member's interval bounds first, then compute its pose and AABB into a per-view slot that
  is filled once (for example `OnceLock<QueryEntry>`, or a pose array with a filled bitset). Whole-view
  reads (`collider_info`, `triangles`, `collider_count`) fill what they touch.
- `build_interval` does no map lookup per member: keep each recorded collider's radius and record
  index beside the slot entries, and group by body with a sort of indices into a reused buffer, not
  a `BTreeMap` of `Vec`s.
- `record_rewind` does no map lookup per collider: `hit_index` holds what recording needs (backend
  handle, body, kind), and a collider already in the previous slot does not touch the side table.
- Removed cover goes in its own small tree with each record's `[since, removed_at)`, so removing
  cover never drops the interval trees.

**Tests.** Every `tests/rewind.rs` test stays green unchanged. A view built lazily and an eager
reference give identical `RayHit`s for 1,000 random rays at 20 view times, with rotating bodies.
`stats().memory_bytes` at 16 × 20 × 33 with every tree built stays under 1 MiB, and stays unchanged
over 100 steady ticks.

**Benches** (cloud VM, release, reported in the PR and the spec):
- `bench_rewind_rays_16` (lag compensation only, rotating hitboxes) ≤ 0.1 ms;
- `view_at` at 320 colliders ≤ 2 µs warm;
- one interval build at 320 members ≤ 10 µs;
- recording 320 colliders ≤ 10 µs;
- `bench_rewind_rays` on 4 workers, reported against 0.15 ms. A miss goes in `Still open:` and names
  what is left: the live `SceneQuery` ray cost, Morton-ordered batches, worker count.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Results identical to PHYS-08's; no allocation per member on the view path; no map
lookup per collider on the record or build path.

**Built.** A `RewoundView`'s dynamic tree is `RewoundEntries`: the interval's tree, the view's
fraction and one `OnceLock<QueryEntry>` per member in a single boxed slice. A query walks the
interval's body leaves, tests each member's interval bounds (the box around its two centres grown
by its bounding radius, computed from the slot entries, not stored), and only then poses it once;
`collider_info` and `triangles` fill what they reach and `collider_count` fills nothing. Slot
entries carry their side-table index (44 bytes each, was 40) and sit behind an `Arc`, so an interval holds its two slots'
entries and the side table by `Arc` and keeps only a next-slot index per member. The side table
is a slab (`Arc<Vec<_>>`, copied only when a collider joins while a tree shares it) with each
record's age beside it; `push` takes a collider's record from the previous slot by a forward
cursor, and only a collider new to the window looks up the handle index or reads its metadata.
`build_interval` groups members by body with one sort of `(body, member)` keys, skipped when they
are already in order. `hit_index` holds each collider's body and kind. Removed cover is a
`CoverTree` of its own with each record's `[since, removed_at)`, rebuilt only when cover changes,
so removing cover no longer drops the interval trees. Every `tests/rewind.rs` test is unchanged
and green; `a_lazy_view_hits_what_an_eager_one_does` (in `src/rewind.rs`) compares 1,000 random
rays at each of 20 view times against every entry posed up front, with turning cuboid hitboxes and
removed cover. Memory at 16 × 20 × 33 with every tree built is 684,720 B (was about 0.98 MB) and
steady over 100 ticks.

Benches on a 4-vCPU cloud VM in release (three runs each): `bench_rewind_rays_16` 0.020–0.034 ms
(was 0.27–0.48 ms); `bench_rewind_view_320` (one warm view) 0.4–0.6 µs; `bench_rewind_interval_320`
(the first view in the interval the last step opened, cold after the step) 7.9–9.7 µs, about
4.9 µs warm; `bench_rewind_record_320` (recording one slot, no step, in `src/rewind.rs`) 7.1 µs;
`bench_rewind_rays` 0.20–0.24 ms on 4 workers (was 0.32–0.50 ms) and 0.24–0.31 ms serial.

Still open:
- `bench_rewind_rays` is over 0.15 ms on 4 workers. What is left is the ray cost itself: 500 rays
  through the live `SceneQuery` narrow phase at 3,000 hitboxes, rays not batched in Morton order,
  and four workers on a 4-vCPU VM.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): the rewind benches on the reference machine (14 workers).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A10, with the reference-machine Person check carried to VER-20; record `reviews/done-sweep/PHYS-19.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-20 Statics in the rewind window

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-19, NETC-07 | done |

**Goal.** A rewound view sees the statics that stood at its time. Today the rewind buffer records
hit-relevant colliders on bodies that move and removed cover, and a view takes every other static
from the live world. NETC-07's cover rule casts against those live statics, so a static that is
not hit-relevant and was destroyed inside the window is forgotten, and a static built or teleported
inside the window counts as cover at every view time, which refuses a hit wrongly. From NETC-07's
review (PR #374), split out of NETC-18 as physics work.

**Read first.** Physics spec: Rewind for lag compensation. Prediction and lag compensation spec:
the cover rule. PHYS-19's Built note (`CoverTree`, removed cover with `[since, removed_at)`).

**Change.**
- A static collider created, moved (a teleport or a changed pose) or destroyed within
  `physics.rewind_ticks` is kept beside the window with its live span: `[since, until)` per pose.
  A view at time `t` takes such a static only when its span holds `t`, and leaves the live
  collider out when it was created or moved after `t`.
- This applies to every static that a view's casts can meet with `skip_rewound`, not only to
  hit-relevant ones, so it covers static cover that is not a hit target.
- Records age out with the window. They count toward `physics.rewind_max_colliders`, or toward a
  separate cap if the budget needs one; an overflow is counted and the view falls back to the live
  static, as now.

**Tests.** A wall built 3 ticks ago is not cover at a view 10 ticks back, and is at a view 1 tick
back; a wall destroyed 3 ticks ago is cover at a view 10 ticks back, hit-relevant or not; a wall
teleported 5 ticks ago blocks at its old place before then and at its new place after. A world
whose statics never change gives the same `RayHit`s as today. `stats().memory_bytes` stays within
the 1 MiB pin at 16 × 20 × 33.

**Benches.** `bench_rewind_rays_16` stays within its row with no static changes, and with eight
static changes in the window.

**Done when.** `cargo test -p euc_physics -p euc_netcode -p euc_gameplay_net`;
`cargo run -p xtask -- ci`.

**Review.** No change to a view when no static changed in the window; the cover rule's results in
`euc_gameplay_net/tests/cover.rs` are unchanged.

**Built.** Provisional on: PHYS-19 and NETC-07 (both `done`).
- **Removed cover for every static.** `cover_entries` no longer filters on `hit_relevant`: a
  detached, destroyed or teleported static is kept at its old pose with `[since, removed_at)`, and
  its query entry keeps its own `hit_relevant`.
- **Changed statics.** `RewindBuffer::change_static(collider, body, since, attached)`, called from
  `attach_collider` on a static body and `teleport_body` on a static one with `since` = tick + 1:
  one record a collider, updated by a later move, dropped when it is removed (its cover then
  starts at `since`, so a static built and destroyed in the window is cover only between the two)
  and when `since` leaves the window. A change at or before the oldest tick is not kept, so a level
  built before the first step records nothing. A view at a tick before `since` gets a masked static
  tree (`QueryTree::masked`: the shared live tree and the hidden handles, sorted, filtered in
  `by_ray`, `by_aabb`, `find` and `len`); with no change after the view time the live tree is shared
  as before, so an unchanged world's views are as they were.
- **Budget.** Removed cover and changed statics together count toward
  `physics.rewind_max_colliders`; an overflow is counted in `dropped` and the view sees the live
  pose. `RewindStats::changed_statics` is new, as is `dropped_statics`, the part of `dropped` that
  is removed cover and changed statics (the rest is hitboxes, which err the other way); a NETC
  follow-up can count verdicts taken while it is above 0. `memory_bytes` counts the records.
- **Restore.** A full restore drops every change after its tick; a body-state restore drops a
  teleport of a restored body and keeps an attachment, which the restore does not take away. Cover
  made from a change record keeps it (`Cover::from_change`), and a restore that brings that pose
  back puts the record back with the cover's `since`, so a static built inside the window, then
  moved or destroyed, and restored to between the two is still left out before it was built
  (the review's required change 1).
- **Tests** (`tests/rewind.rs`): `a_wall_built_inside_the_window_is_cover_only_from_then`,
  `a_wall_destroyed_inside_the_window_is_cover_before_then_hit_relevant_or_not`,
  `a_wall_teleported_inside_the_window_blocks_at_its_old_place_then_its_new_one` (with a wall built
  and destroyed in the window),
  `statics_that_never_change_give_the_same_hits_and_a_full_restore_undoes_a_change`,
  `changed_statics_past_the_budget_are_counted_and_seen_live`,
  `a_wall_built_then_moved_keeps_its_build_tick_through_a_restore_to_between` (full and
  body-state snapshots), `a_wall_built_then_destroyed_keeps_its_build_tick_through_a_restore_to_between`.
  The old teleport test's last check
  now expects the new pose to be left out before the move. The 1 MiB memory pin holds;
  `euc_netcode`, `euc_gameplay_net` and `euc_gameplay_weapons` tests pass unchanged.
- **Benches** (release, this container): `bench_rewind_rays_16` 0.036 ms median;
  `bench_rewind_rays_16_changed_statics`, the same with eight static walls teleported across the
  rays' plane inside the window, 0.026 ms. Both are inside the 0.1 ms row.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 17, reviewed in `reviews/phys20-pr378-review.md`; record `reviews/done-sweep/PHYS-20.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### PHYS-17 Snapshot and restore cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-07 | done |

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
world mass-property update, which stays as long as the backend keeps the bodies (PHYS-10e). Tests:
`the_binary_format_is_unchanged` (hand-written `MPSN` bytes, which the PHYS-07 code also reads and
writes back unchanged), `into_variants_match_and_refuse_cleanly` and
`snapshot_filtered_into_reuses_its_buffers`.

Still open:
- Person check: met by the owner's acceptance of the miss (0.136 to 0.143 ms on a cloud VM against
  the 0.1 ms row, under the 0.2 ms hard limit; Ollie, 2026-11-20, message
  cmsg_01LTfZgig7JEGHXLqUk7Vi148m3GMitgUTSLg7wArGHcEW, and reviews/done-sweep/batch10-ruling-b.md
  B13). The row is unchanged.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): run bench_snapshot_restore (in-memory) on the reference machine against 0.1 ms / 0.2 ms. A result over 0.2 ms reopens PHYS-17 as a defect; a result over 0.1 ms goes to a person as a budget question.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B13, with the rollback budget miss accepted by the owner and the reference-machine run carried to VER-20; record `reviews/done-sweep/PHYS-17.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### Regions, seams and origin moves, split (was PHYS-06)

PHYS-06 (P4, XL, depends on PHYS-04 and WPART-01) was split on 2026-12-10, when it was expanded
against `main`, into six packages, in order: PHYS-06a (the region grid and one backend world per
region), PHYS-06b (static collider batches inserted as prebuilt subtrees, which terrain's
height-field tiles use), PHYS-06c (the `static_colliders` cell payload, cooked and streamed),
PHYS-06d (queries and rewind across regions) and PHYS-06e (bodies crossing a region edge, seams,
and the seam property test). A sixth, PHYS-06f (moving a live world's origin), was dropped by
Ollie's ruling below; its id is not reused. PHYS-09 (now PHYS-09c) depends on PHYS-06e and TERR-03 on
PHYS-06b. The outline's sizing was low: the five come to about 18 agent-days.

What the code is today, which the split is written against: one `rapier3d` pipeline and one set
of bodies and colliders per `PhysicsWorld`, every local `f32` position measured from the fixed
`PhysicsWorldDesc::origin` (`world.rs`, `local`, which refuses a point past
`WorldPos::MAX_LOCAL_RANGE`, 4,096 m, with `OutOfRegion`). `BodyState` (and so `MPSN` version 1)
holds local `f32` poses. `SceneQuery` holds one static and one dynamic `QueryTree` (parry `Bvh`),
and the static tree is rebuilt from every static collider whenever any static changes
(`PhysicsWorld::query`), so inserting a cell's statics costs time in proportion to every static
in the world. The `RewindBuffer` keeps poses relative to the world origin and asserts views use
it. No `insert_static_batch`, no `StaticColliderBatch` and no cell payload kind for colliders
exist. World partition already moves the client's render origin (WPART-07) and, by the spec's
integration row, does not touch physics: regions keep fixed `f64` origins.

Choices these packages are written on, ruled by Ollie on 2026-12-10 (PR #985, each on the
recommended option):
- **One backend world per region.** "In-house region islands" means the region manager, seams
  and per-cell static subtrees are engine code, while each region's bodies are still stepped by
  a `rapier3d` pipeline of its own in that region's `f32` frame. PHYS-09 and PHYS-10 replace the
  backend inside a region, not the region manager.
- **Seams by contact-group migration.** A group of bodies in contact or joined across a region
  edge is owned whole by the region of its lowest `BodyHandle` while every member is inside that
  region's 64 m margin; neighbours' bodies in the margin are kinematic ghosts used for detection
  only. No pair is solved twice and no pair is solved one-sided for more than its first tick.
  A group that cannot fit in one margin splits at the seam and is counted.
- **No live origin move.** PHYS-D1 rejected "single origin with rebasing", and the
  world-partition row says regions keep fixed origins, so PHYS-06f is dropped: with PHYS-06a to
  PHYS-06e a large world needs no physics origin move.

### PHYS-06a Region grid: one backend world per region

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-04, WPART-01 | done |

**Goal.** A `PhysicsWorld` built with a region grid divides space into square regions on x–z,
each with a fixed `f64` origin at its centre and its own backend pipeline, bodies, colliders and
joints in local `f32`. A body or collider goes to the region that holds its position; regions
are made when something first lands in them and dropped when empty; awake regions step in a
fixed order, one job each, with every result merged in `RegionId` order. A world built without a
grid is today's world, byte for byte.

**Read first.** Module spec: "World, regions and coordinates", "Step pipeline", "Determinism",
"Memory", invariants 2 and 4, PHYS-D1. This build spec's "Where the code stands" and the split
paragraph above. `src/world.rs` (`PhysicsWorldDesc`, `PhysicsWorld`, `State`, `local`,
`world_pos`, `create_body`, `attach_collider`, `create_joint`, `step`, `snapshot`, `restore`,
`state_hash`, `stats`), `src/types.rs` (the handle macro), `src/snapshot.rs` (`BodyState`, MPSN
v1), `src/ecs.rs` (the sync systems). `euc_math`'s `WorldPos::MAX_LOCAL_RANGE`. PHYS-44 and
PHYS-46 (the pool a world steps on).

**Change.** `src/region.rs` (new: `RegionId`, `RegionGrid`, the per-region backend sets);
`src/world.rs` (the world holds a `BTreeMap<RegionId, Region>`; handles become engine slots that
map to a region and a backend handle); `src/snapshot.rs` (MPSN version 2: a region id per body,
version 1 still read); `src/ecs.rs` only where it reads the origin; `tests/regions.rs` (new);
`physics.settings.ron` (`physics.region_size_m` live, range); the module spec's Implementation
status, its API sketch (`PhysicsWorldDesc::regions`) and `progress.md`.

**API.**

```rust
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RegionId { pub x: i32, pub z: i32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionGrid { pub anchor: WorldPos, pub size_m: f64 }   // anchor: a region corner
impl RegionGrid {
    pub fn new(anchor: WorldPos, size_m: f64) -> Result<RegionGrid, PhysicsError>;
    pub fn region_of(&self, p: WorldPos) -> RegionId;           // floor, ties to the +x/+z side
    pub fn origin(&self, r: RegionId) -> WorldPos;              // centre; y = anchor.y
    pub fn bounds(&self, r: RegionId) -> (WorldPos, WorldPos);  // core, without the margin
}
pub const SEAM_MARGIN_M: f64 = 64.0;

pub struct PhysicsWorldDesc { /* … */ pub regions: Option<RegionGrid>, }  // None: one region at `origin`
impl PhysicsWorld {
    pub fn region_grid(&self) -> Option<&RegionGrid>;
    pub fn body_region(&self, body: BodyHandle) -> Option<RegionId>;
    pub fn regions(&self) -> impl Iterator<Item = RegionId> + '_;    // ascending
}
pub struct PhysicsStats { /* … */ pub regions: u32, pub regions_active: u32, pub beyond_margin: u32 }
pub struct BodyState { /* … */ pub region: RegionId }  // translation stays region-local f32
```

**Steps.**
1. `RegionGrid::new` refuses a non-finite anchor, a size that is not a whole number of metres,
   and a size whose half plus `SEAM_MARGIN_M` passes `MAX_LOCAL_RANGE`. Region origins are whole
   metres when the anchor is, so origins and their differences are exact in `f32` and `f64`.
2. Move today's single backend state into a `Region` and hold regions in a `BTreeMap`. With
   `regions: None` the world has exactly one region at `desc.origin` with id `(0, 0)`, and
   every existing test, golden and state hash is unchanged (this is the WP's main regression
   check).
3. `BodyHandle`, `ColliderHandle` and `JointHandle` stay engine handles (index and generation
   from one world-wide allocator, as today), mapped to `(RegionId, backend handle)`. A joint's
   two bodies must share a region; `create_joint` across regions is `PhysicsError::InvalidValue`
   until PHYS-06e moves joined bodies together.
4. `create_body`, `teleport_body` and `attach_collider` place by position: a body goes to
   `region_of(pos)`, converted with that region's origin. A body that later leaves its region's
   core plus margin stays where it is and is counted in `beyond_margin` (PHYS-06e moves it).
5. `step` steps each region with an awake dynamic or moving kinematic body as one job on the
   world's pool (PHYS-44), in ascending `RegionId` order of results. Events, `GeometryChanged`,
   rewind entries and stats are gathered per region and merged in the order the world already
   sorts them (body handles), so nothing depends on worker count or region job timing.
6. A region holding no body, collider, joint or static is dropped at the end of the step that
   empties it; the next thing that lands there makes it again. `snapshot()` (full, bit-exact)
   clones every region; `restore` replaces the region set.
7. MPSN version 2 writes a region id per body; reading version 1 assumes region `(0, 0)`, which
   is right for every world a version 1 file was written from.
8. `physics.region_size_m` becomes live through `from_settings` (as an `f64` whole number of
   metres) and is used only when a game asks for a grid. Its `max` drops from 8,192 to 8,064, the
   largest multiple of the 128 m cell whose half plus the margin fits `MAX_LOCAL_RANGE`.

**Tests** (`tests/regions.rs` unless named).
- `no_grid_world_is_unchanged`: the determinism scenes' state hashes and MPSN bytes (with the
  version byte read as 1) equal the values pinned before the change.
- `region_of_and_origin_round_trip`: 10,000 seeded points within 200 km, at region edges and
  corners included; `region_of(origin(r)) == r` and every point is inside its region's core.
- `grid_refuses_bad_sizes`: fractional, non-finite, too large.
- `bodies_go_to_the_region_holding_them`: bodies at 150 km in nine regions report the right
  `body_region` and their `WorldPos` pose to the last `f64` bit the `f32` frame allows.
- `regions_step_the_same_on_any_worker_count`: 1,000 bodies in 16 regions at 150 km, 600 ticks,
  identical `state_hash` on 0, 1, 2 and 4 workers and against a one-job-at-a-time run.
- `empty_regions_are_dropped` and `full_snapshot_restores_the_region_set`.
- `snapshot.rs`: `mpsn_v1_reads_as_region_zero`, `mpsn_v2_round_trips_region_ids`.

**Settings.** `physics.region_size_m`: `live: true`, `max` 8,064 (2,816 since PHYS-62). No new keys.

**Done when.** `cargo test -p euc_physics -p euc_gameplay -p euc_gameplay_net`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No `f32` world position anywhere in the new code (invariant 4). No `HashMap` over
regions. A world without a grid makes no extra allocation per step and its goldens did not move.
MPSN version 1 files still read.

**Built.** `src/region.rs` (`RegionId`, `RegionGrid`, `SEAM_MARGIN_M`, the engine
handle `Slots`) and `src/world/grid.rs` (the grid world). A grid world is an outer
`PhysicsWorld` that keeps the engine handles, ECS links, tick and merged events, and holds a
`BTreeMap<RegionId, PhysicsWorld>` of region worlds without a grid, each built from the world's
description with the region's origin and no rewind buffer, so every region runs the existing
single-region code unchanged. Every public method that touches a body, collider or joint routes
through the handle maps; a world without a grid takes none of the new branches.
- **Unchanged without a grid.** `no_grid_world_is_unchanged` pins the determinism pile's 200
  folded state hashes, its last hash, and the bytes of a full and a moving-bodies snapshot,
  taken on `34833eb` before the change; they still write `MPSN` version 1. The whole
  `euc_physics` suite passes unchanged apart from one line: `hostile_bytes_never_panic` now uses
  version 3 as the unknown version, since 2 is read.
- **Placement.** `create_body` places by position; `attach_collider` follows its body.
  `teleport_body` inside the body's core plus margin stays in its region, and past it moves the
  body (colliders re-attached from their stored descriptions, velocity kept, engine handles
  unchanged) to the region that holds the target; a jointed body cannot leave (until PHYS-06e).
  A joint to the world gives `frame_b` from the world's origin, converted to the region's in
  `f64`. `create_joint` across regions is `InvalidValue`. `set_kinematic_target` past the
  region's 4,096 m is the region world's `OutOfRegion`.
- **Step.** Regions with an awake dynamic body or any kinematic body step one job each through
  `JobSystem::parallel_chunks_mut` (chunks of 1); the rest advance their tick and release held
  bodies without running the backend. Events from each region are appended in `RegionId` order
  and stably sorted by the world's event key; geometry changes are drained in region order.
  Regions whose world holds no body are dropped at the end of the step (their pending geometry
  changes kept).
- **Snapshots.** `snapshot()` is a `GridSnapshot` (outer state, handle maps, one full snapshot
  per region); `restore` replaces the region set. Body-state snapshots hold engine handles,
  region-local poses and each body's region, check every body's region and kind before any
  change, and restore through each region's own restore. `restore_present` filters the same
  way. The layout hash adds the grid, so a grid snapshot never restores into a world without one.
- **Hash and stats.** `state_hash` walks bodies in engine handle order with their region;
  `stats` sums the regions and adds `regions`, `regions_active` (last step) and `beyond_margin`.

Differences from the WP:
- **`region_size_m` field.** The setting goes live as `PhysicsWorldDesc::region_size_m` (rounded,
  clamped to 256..=8,064, since PHYS-62 to 256..=2,816) and `PhysicsWorldDesc::grid_at(anchor)`, since `regions` holds a whole
  grid with its anchor, which no setting gives.
- **Whole-metre origins.** Step 1's "origins are whole metres when the anchor is" holds for an
  even size (half of an odd size is a half metre); `RegionGrid::new` refuses only fractional
  sizes, as the WP says, and the doc says so.
- **Region jobs.** One job per region through `parallel_chunks_mut`, not `Scope::spawn` with a
  `JobDesc`, so `euc_physics` gains no `euc_memory` dependency; jobs are tagged as the pool's
  chunks are.
- **Full-size worker test in release.** `regions_step_the_same_on_any_worker_count` runs 16
  regions of 9 bodies for 120 ticks in `cargo test`; the WP's size (1,000 bodies, 600 ticks,
  five runs) is `regions_step_the_same_on_any_worker_count_at_full_size`, ignored, because it
  took about nine minutes in debug on a loaded container. It passes in release in 9 s
  (`cargo test --release -p euc_physics --test regions -- --ignored`).
- **Added.** `teleport_moves_a_body_to_another_region` (the move, its handles and velocity, and
  the old region dropped), and `snapshot.rs` checks that a version 2 file refuses every cut.

Left for later packages, as their WPs say: a grid world's `query()` holds no colliders and
`rewind()` is `None` (PHYS-06d); `step_subset` on a grid world is `InvalidValue` and a body past
its margin stays and is counted (PHYS-06e); `debug_draw` draws nothing on a grid world.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 13: MARK; built in #1008 (`0c34a8e34`); retro read in the ruling (no review named #1008); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### PHYS-06b Static collider batches as prebuilt subtrees

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-06a, PHYS-16 | done |

**Goal.** A cell's static colliders arrive as one `StaticColliderBatch` and go into the world in
one call whose tick-thread cost does not grow with the statics already loaded or with the batch's
part count: the batch's shapes, its backend compound and its query BVH are built beforehand on
any thread, and inserting it adds one entry to its region's broadphase and to a small top-level
query tree. Removing it is as cheap. A terrain tile's height field is a batch of one part.
`bench_cell_insert` (5,000 colliders) meets its row.

**Read first.** Module spec: "Collision detection" (broadphase), "Data formats and schemas"
(`StaticColliderBatch`, the `.mphys` note on version-2 sections), "Memory", "Scene queries and
hitscan", Performance budgets (`bench_cell_insert`, static colliders resident), PHYS-D8, PHYS-D11.
`src/world.rs` (`query`, `query_entries`, `published.statics`, `attach_collider`, the cooked shape
cache), `src/query.rs` (`QueryTree`, `QueryEntry`, `RayHit`, `SweepHit`), `src/cooked.rs`,
`src/local_frame/composite.rs` (how compounds are queried far from their origin, PHYS-29),
`euc_physics_format`.

**Change.** `euc_physics_format/src/static_batch.rs` (new: the `MPSB` format);
`euc_physics/src/static_batch.rs` (new: `StaticColliderBatch`, `PreparedStaticBatch`);
`src/world.rs`, `src/query.rs` (a two-level static tree); `src/debug.rs` (batch bounds);
`tests/static_batch.rs` (new); `tests/bench_cell_insert.rs` or a `bench_*` in an existing bench
file; `verify/baselines/reference/euc_physics.json` (`budgets-sync --write`); the spec's
Implementation status and `progress.md`.

**API.**

```rust
// euc_physics_format
pub struct StaticBatchPart {
    pub shape: PartShape,              // a primitive, or an index into `shapes`
    pub translation: [f32; 3],         // relative to the batch origin
    pub rotation: [f32; 4],
    pub material: u16, pub layer: u8, pub user_tag: u32,
}
pub enum PartShape { Ball(f32), Cuboid([f32; 3]), Capsule { half_height: f32, radius: f32 },
                     Cylinder { half_height: f32, radius: f32 }, Cooked(u32) }
pub struct StaticBatchData { pub origin: [f64; 3], pub shapes: Vec<Vec<u8>>, pub parts: Vec<StaticBatchPart> }
pub fn encode_static_batch(b: &StaticBatchData) -> Vec<u8>;
pub fn decode_static_batch(bytes: &[u8]) -> Result<StaticBatchData, FormatError>;

// euc_physics
pub struct StaticBatchId(/* index + generation */);
pub struct PreparedStaticBatch;                   // Send + Sync; holds shared shapes and BVHs
impl PreparedStaticBatch {
    pub fn prepare(data: &StaticBatchData, grid: Option<&RegionGrid>) -> Result<Self, PhysicsError>;
    pub fn bounds(&self) -> (WorldPos, WorldPos);
    pub fn memory_bytes(&self) -> usize;
}
impl PhysicsWorld {
    pub fn insert_static_batch(&mut self, batch: &PreparedStaticBatch) -> Result<StaticBatchId, PhysicsError>;
    pub fn remove_static_batch(&mut self, id: StaticBatchId) -> Result<(), PhysicsError>;
    pub fn static_batches(&self) -> usize;
}
pub const NO_PART: u32 = u32::MAX;
pub struct RayHit { /* … */ pub part: u32 }       // and SweepHit, OverlapHit: NO_PART off a batch
```

**Steps.**
1. `MPSB` version 1 in `euc_physics_format`: header in the `.mphys` style (magic, version,
   lengths, blake3 of the payload), `f64` origin, a table of embedded `.mphys` shapes deduplicated
   by content hash, then parts. Canonical form, so one batch gives one file; hostile bytes are an
   error, never a panic; limits: 65,535 parts, 4,096 shapes.
2. `PreparedStaticBatch::prepare` decodes, refuses non-finite or out-of-range values, and
   builds: shared backend shapes (through the world-independent cooked loader, shared by content
   hash as PHYS-16 does); for each distinct `layer` among primitive and convex parts, one
   backend compound whose frame is the batch origin; for each trimesh or height-field part, one
   backend shape of its own (parry compounds do not hold composite children); and one query BVH
   over every part. It runs on any thread, does not touch a world, and is deterministic.
3. A batch must lie in one region's core plus margin (cells are aligned to regions, so a cell's
   loose bounds do). `insert_static_batch` checks the grid it was prepared for matches, then adds
   one fixed backend body with the compound and composite colliders to the region, and one leaf
   to the region's top-level static query tree (rebuilt over batch roots and loose statics only,
   never over parts). A batch whose bounds reach into a neighbour's margin is also inserted there
   as a ghost static (same shared shapes), so contacts and queries near the seam see it.
4. Query results for a batch part carry its `material`, `user_tag`, the backend feature, and
   `part`; `entity` is `None` and `body`/`collider` name the batch's body and collider.
   `GeometryChanged` is sent for the batch bounds and layers on insert and remove.
5. Loose statics (`attach_collider` on a fixed body) keep working; their part of the static
   tree is rebuilt as today, but no longer together with every batch's parts.
6. Rewind views read the current statics, so batches need no rewind work; hit-relevant cover
   stays a loose collider, not a batch part.
7. `bench_cell_insert`: prepare off the clock, then time `insert_static_batch` plus the next
   `query()` for one batch of 5,000 parts (mixed cuboids, capsules and hulls, and one 64 × 64
   height field) into a world already holding 200 batches.

**Tests** (`tests/static_batch.rs`).
- `batch_ray_hits_match_loose_colliders`: 2,000 seeded rays against a batch and against the same
  parts attached one by one: same hit, distance within 1e-5 m, same material, tag and feature.
- `insert_cost_does_not_grow_with_loaded_batches`: the count of BVH nodes built on insert is the
  same with 1 and with 500 batches loaded (a counter, not a clock).
- `remove_restores_the_world`: state hash and query results equal those before the insert.
- `heightfield_tile_batch_matches_attached_heightfield` (TERR-03 uses this path).
- `seam_batch_is_seen_from_the_neighbour`: a batch at a region edge stops a body and a ray on
  either side of the seam.
- `prepare_is_deterministic` (same bytes, same BVH hash on 1 and 4 threads) and
  `hostile_batch_bytes_are_an_error` (truncated, wrong hash, huge counts).
- `steady_state_allocates_nothing` extended: queries against batches in the allocation test.

**Settings.** None.

**Done when.** `cargo test -p euc_physics_format -p euc_physics`; `bench_cell_insert` logged in
release within 0.5 ms; `cargo run -p xtask -- budgets-sync --check`; `cargo run -p xtask -- ci`.

**Review.** `euc_physics_format` still has no parry or rapier dependency. No parry type in the
public API. The tick thread does no work proportional to the batch's part count (read the insert
path). `budgets-sync` committed with the row; `verify/baselines` is a protected path a person
approves.

**Built.** `euc_physics_format/src/static_batch.rs` (new): `MPSB` version 1 as step 1, with
`canonical_static_batch` beside the encoder and decoder. `euc_physics/src/static_batch.rs`
(new): `PreparedStaticBatch` with `prepare`, `bounds`, `memory_bytes`, `parts`, `body` and
`part_collider`; batches group primitive and convex parts into one backend compound per layer
and material (not per layer only: a backend collider has one material, and friction and
restitution come from it), and a cooked convex decomposition's hulls join that compound. Query
entries get handles from the batch's content hash (top bit of the index set), so the prebuilt
tree needs no rewrite on insert and hits are the same on every machine. `src/query.rs`: a
layered static tree (`QueryTree::layered`) of the loose statics' tree and a `BatchLayer` (one
leaf per batch, changed in place by insert and remove); `part` on `RayHit`, `SweepHit`,
`OverlapHit`; `NO_PART`. `src/world/batches.rs` (new): `insert_static_batch`,
`remove_static_batch`, `static_batches`, the layer kept by batch epoch across queries and
rebuilt after a restore. `src/world/grid.rs`: home region plus ghosts in the neighbours the
batch's bounds reach; `src/region.rs`: batch handles pass through `HandleMaps`. `src/debug.rs`:
`DebugCounts::batches`, one box per batch.

**Measured against the test list.** `tests/static_batch.rs`: 2,000 seeded rays against 400 mixed
parts (cuboids, capsules, balls, cylinders, hulls) as a batch and attached one by one hit the
same part within 1e-5 m with the same material, tag and feature, and a layer filter agrees;
overlaps and `collider_info` name the parts; 200 character moves end within 1e-4 m and sphere
sweeps hit the same part. The leaves built by an insert and the next query are 1 with 1 batch
loaded and with 500, and a remove builds none (`faults::tree_leaves_built`). Insert then remove
gives back the state hash, the same 500 ray answers and one `GeometryChanged` each; the same
batch twice is refused; a full snapshot and restore bring batches back and take them away. A
64 × 64 height field batch answers 1,000 rays as the attached height field does and a ball rests
on it. A wall batch across a region seam stops rays and bodies from both sides; a batch outside
its region's margin, and a batch prepared without the grid, are refused. Prepare gives the same
handles, bounds, memory and ray answers on 4 threads; truncated bytes, a wrong hash, a bad shape
index, a zero rotation, bad shape bytes and a non-finite origin are errors.
`tests/region_alloc.rs` now has a batch in each of its two regions and still allocates nothing.
`bench_cell_insert` (`tests/bench_cell_insert.rs`, release, a cloud container): median 0.036 ms
over 15 samples against the 0.2 ms row; before batch colliders had no density it was 1 ms,
spent summing the compound's mass properties.

**Still open.** Shapes are shared by content within a batch, not across batches or with a
world's cooked-shape cache (prepare has no world). A world without a grid whose origin is not
`(0, 0, 0)` moves the batch's tree on insert, a cost in its parts; grid worlds and worlds at the
default origin never do. The full gate has not run on this branch yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 7: built in #1086. `bench_cell_insert` 0.036 ms (row 0.5 ms); `insert_cost_does_not_grow_with_loaded_batches` passes; `verify/baselines` unchanged. Insert into a non-grid world off the default origin is PHYS-51. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### PHYS-06c Static colliders stream with their cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-06b, WPART-30, WPART-35 | review |

**Goal.** The world cook writes each cell's static colliders as a `static_colliders` payload,
and a `CellPayloadKind` prepares the batch in the cell's staging step (off the tick thread) and
inserts it into the session's `PhysicsWorld` when the cell activates, removing it when the cell
deactivates. A world built with a partition gets a physics region grid aligned to its cells.

**Read first.** World-partition spec: payload kinds, "Cell state machine", the physics row of
Integration points; WPART-06, WPART-22, WPART-30 (staging in the cell arena) and WPART-35 (the
cook's `static_meshes` writer, the pattern to follow). `euc_world/src/activate.rs`
(`CellPayloadKind`); `euc_world_render/src/statics.rs` (a kind in a crate of its own above
`euc_world`); `euc_world_cook`. Physics: PHYS-06b's API.

**Change.** `crates/world/euc_world_physics` (new, L3, client and server): the
`StaticCollidersKind`, `grid_for(&GridDesc, region_size_m)`, the plugin wiring, `tests/`;
`engine/layers.ron` (protected: the crate at L3 and the peer edge
`("euc_world_physics", "euc_world")`); `engine/Cargo.toml`; `euc_world_cook` (writes the payload
from colliders the cook's input already lists); both module specs' integration rows naming the
edge; `progress.md`.

**API.**

```rust
pub const STATIC_COLLIDERS_KIND: &str = "static_colliders";
pub struct StaticCollidersKind;                 // impl CellPayloadKind
pub fn grid_for(grid: &GridDesc, region_size_m: f64) -> Result<RegionGrid, WorldPhysicsError>;
```

**Steps.**
1. `grid_for` requires the region size to be a whole multiple of the cell size and anchors
   the region grid on a cell corner, so every cell lies in exactly one region.
2. Staging decodes and prepares the batch in the cell's arena step, so a cell that is
   cancelled before activation costs the tick thread nothing.
3. Activation inserts and keeps the `StaticBatchId` with the cell; deactivation removes it. A
   data layer's static colliders arrive and leave the same way as the layer.
4. The cook writes `static_colliders` from the cell's collider list in the cell's fixed order,
   embedding each cooked shape once per cell.

**Tests.** Activation and deactivation of a 3 × 3 cell block on fake IO insert and remove
exactly their batches, in a world at 150 km; a cancelled cell inserts nothing; the cooked payload
is byte-identical across two cooks; a ray cast before, during and after streaming a cell hits the
cell's statics exactly while it is active; `grid_for` refuses a region size that is not a
multiple of the cell size.

**Settings.** None.

**Done when.** `cargo test -p euc_world_physics -p euc_world_cook`; `cargo run -p xtask --
check-deps` and `check-server`; `cargo run -p xtask -- ci`.

**Review.** The `layers.ron` row and edge have the architect's sign-off. `euc_world` gains no
dependency on physics. No staging work on the tick thread.

**Built.** `crates/world/euc_world_physics` (new): `StaticCollidersKind`, `StreamedColliders`,
`register_static_colliders`, `grid_for`, `align_regions` (`src/lib.rs`, `src/kind.rs`), and a cell's
parts by region (`src/split.rs`). `euc_world_cook/src/colliders.rs` (new): `build_static_colliders`,
`scale_cooked_shape`; the world command (`world_command.rs`) makes the payloads from the project's
cooked colliders. `euc_world`: `CellPayloadKind::staged_ready` and `STATIC_COLLIDERS_KIND`.
`engine/layers.ron`: the crate at L3 and the one peer edge; no other edge was needed.

**Where it differs from the plan above.**
- **`staged_ready` in `euc_world`.** Payload kinds were staged on the tick thread, so "off the tick
  thread" needed a way for a cell to wait for a job. It is asked before the cell's entities are
  spawned, not after: a crate that spawned first would fall until its floor arrived.
- **The name is in `euc_world`** and re-exported, so the cook can use it without linking physics.
- **The kind takes the world's `GridDesc`** (`StaticCollidersKind::new(grid)`) to refuse another
  cell's payload. It reads the regions and the origin from the `PhysicsWorld`, so the two cannot
  disagree.
- **A batch is not in the cell's arena.** Its shapes are the backend's own reference-counted ones,
  which an arena cannot hold; the job's allocations carry `MemTag::Physics`.
- **"Every cell lies in exactly one region" is true of leaf cells.** A higher level's cell can be
  larger than a region, and a leaf cell's collider can hang over the edge. Parts go by the region
  each one's middle is in, a batch per region, each measured from its region's origin.
- **Scale.** The batch format has none, so the cook bakes an object's scale into its shape.
- **Interiors.** A collider in an interior goes in its host cell's payload, so it is there
  whenever the host is. The kind takes no interior payloads.
- **The same colliders in two layers** are refused by physics the second time, logged and counted,
  and go in when the layer that has them leaves.

**Measured against the test list.** `euc_world_physics/tests/streaming.rs`: at 150 km, a 3 × 3
block's cells each add and take away exactly their batch; a ray hits a cell's colliders while it is
active and not before or after; the state hash comes back to the empty world's, and with two
workers and with none the full world's is the same. With the pool's only worker held, 50 ticks pass
with the cell waiting, no batch and no entity; one given up then inserts nothing and loads as usual
later. Layers, two layers with the same collider, a 4,096 m cell over four regions, a collider over
a region's edge, the corner where four of the widest regions meet, a payload for
another cell and one that is not a batch, and `grid_for`'s refusals. `euc_world/tests/staging.rs`:
a kind is asked once a tick, for a cell and for a later layer, with nothing spawned until it says
yes, and its error fails the cell. `euc_world_cook`: the same bytes whatever the order and in a
second cook, each shape once, scaled and mirrored shapes keep their volume and their outside out.

**Still open.** The tick thread copies the payload's bytes for the job, and an insert is not quite
free of the batch's size: about 5, 30 and 200 µs for 500, 5,000 and 50,000 colliders (release, a
cloud container, the review's measurement). A tick thread that waits on the pool can be given a
prepare job to run meanwhile (about 3 ms for 5,000 colliders), until waits take jobs by priority
(KERN-11d). A browser build has no workers and prepares on its one thread.

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): batches measured from
their region's origin, without which a cell in the corner of a very wide region went live with no
floor (PHYS-62 made regions that wide impossible, after the ruling); the batch freed
on a job; the costs above as numbers; PHYS-61 and PHYS-62 filed. The differences from the plan are
accepted.
Architect's sign-off (delegated, Decision Maker, 2026-12-25): `engine/layers.ron` gains
`euc_world_physics` at L3 and the one peer edge `("euc_world_physics", "euc_world")`. `euc_world` gains
no dependency on physics, nor physics on it. `CellPayloadKind::staged_ready`, a provided method that
answers ready by default, is approved too.

### PHYS-06d Queries and rewind across regions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-06a | done |

**Goal.** Every scene query (ray, batch ray, sweep, projectile sweep, overlap, closest point,
the character mover's queries) and every rewound view answers across regions as it does in one:
a query is clipped against region bounds and run in each region's frame, and results are merged
in a fixed order. The rewind buffer records each pose in its region's frame with its region id.

**Read first.** Module spec: "Scene queries and hitscan", "Rewind for lag compensation",
"The character mover", invariants 1, 3 and 5. `src/query.rs` (`SceneQuery`, `batch_raycast`,
`sweep_projectiles`), `src/rewind.rs` (slots, `view_at`, the origin assert), `src/character/`
(how the mover reads `SceneQuery` and its local frame), `src/local_frame/`. PHYS-19, PHYS-20,
PHYS-36, PHYS-43 for the budgets these paths already meet.

**Change.** `src/query.rs` (`SceneQuery` holds per-region trees and origins), `src/rewind.rs`,
`src/character/mover.rs` only where it takes the query's origin, `tests/region_queries.rs`
(new); the spec's Implementation status and `progress.md`.

**API.** No new public names. `SceneQuery::origin()` (if public) becomes the origin of the
region a query starts in; `RewoundView` answers in `WorldPos` as before.

**Steps.**
1. `SceneQuery` publishes, per region, its static and dynamic trees and origin. A world without
   a grid publishes one region, so every query path is unchanged there.
2. A ray or sweep is walked region by region along its path (the regions its swept box
   touches, in order of entry), each segment in that region's frame; the first hit wins, ties to
   the lower `RegionId`. An overlap or closest-point query runs in every region its box touches
   and merges by distance, then body handle. Ghosts (PHYS-06e) and ghost statics are skipped so
   nothing is reported twice.
3. `batch_raycast` buckets rays by start region (then by input index until the Morton ordering
   WP), writes in input order, and keeps the zero-allocation rule with caller buffers.
4. The mover keeps its own query-centred `f64` frame (PHYS-29, PHYS-32); it reads parts from
   every region its envelope touches.
5. Rewind slots store `(ColliderKey, local pose, region id)`; a view converts with that region's
   origin. Removed cover keeps its region.

**Tests** (`tests/region_queries.rs`, scenes at 150 km on a 2,048 m grid).
- `ray_across_three_regions_matches_one_region_world`: 5,000 seeded rays crossing seams against
  the same scene built without a grid at a local origin: same hits, distance within 1e-4 m.
- `sweep_and_overlap_at_a_corner` (four regions meet).
- `batch_rays_are_in_input_order_on_any_worker_count`.
- `mover_walks_across_a_seam`: a character walking over a seam on a floor of batches keeps the
  mover's rows (PHYS-25) on both sides.
- `rewound_ray_across_a_seam_hits_the_past_pose` (PHYS-08's analytic hits, hitboxes moving
  across a seam).
- The allocation tests for queries, the mover and rewind views run on a two-region world.

**Settings.** None.

**Done when.** `cargo test -p euc_physics -p euc_gameplay -p euc_gameplay_net -p euc_netcode`;
the query and rewind `bench_*` rows logged in release against a one-region run (no row worse by
more than 5%); `cargo run -p xtask -- ci`.

**Review.** Merge order never depends on job timing. No query path converts a world position
to `f32` outside a region frame. Rewind never mutates live state.

**Built.** `src/query_regions.rs` (new): a grid world's `SceneQuery` holds `RegionParts`, one
`RegionPart` per region (the region's own query, shared, with the world box around its
colliders); rays and sweeps clipped in `f64` per part and run in its frame, first hit wins, ties
to the lower `RegionId`; overlap, triangles and closest point merged; filters and results
translated through `HandleMaps` (`region.rs`), which keeps removed handles for the rewind window;
the mover on the one part its reach touches or on a merged view at a seam. `src/world/grid.rs`:
the grid query (rebuilt only when a region's query or the maps changed), region worlds with their
own rewind buffers, lent to them by `PhysicsWorld::lent` for each operation that may record,
idle regions recording their slot, and a dropped region's buffer kept for its window.
`src/rewind.rs`: a grid world's buffer holds the regions' buffers and answers `view_at`, `pose_at`,
`stats` and `misses_dropped_static` for all of them. `src/query.rs`: the dispatch at the top of
each public query, `QueryTree::bounds`, `SceneQuery::empty`. A world without a grid takes none of
these paths. Tests: `tests/region_queries.rs` (six tests, below) and `tests/region_alloc.rs`
(harness off: warm rays, sweeps, closest points, projectile batches, the mover and a rewound
view on two regions allocate nothing).

**Measured against the test list.** The one-region world is built at an origin on the corner, so
its local coordinates stay small, while a region frame rounds a pose to about 6e-5 m per axis 1 km
from its centre: rays are compared across the surface they hit, within 2e-4 m, not as distances
within 1e-4 m (a grazing ray turns that rounding into a longer distance). Sweeps hit the same
colliders, but a parry shape cast moves by millimetres with where on its path it starts, in one
world (a ball cast 21 m onto a box: 3 mm), so the test holds the grid's worst difference to twice
the one-region world's own spread for the same casts started halfway (measured: 2.0 cm against
1.5 cm on casts of tens of metres). The mover's walk over both seams stays within 5 mm of the
one-region world's over 60 moves, with the same ground and hits each move. Bucketing batch rays by
start region (step 3) was not needed: each ray is cast whole and written to its own slot, so the
batch keeps input order on any worker count without it.

**Speed against a one-region run.** `tests/bench_region_queries.rs` (ignored) times each row on three
worlds with their samples interleaved: no grid, the scene inside one region of a grid, and the scene
on the corner where four regions meet. The first run found grid worlds up to 57% slower, so handles are
now translated through a dense table per region where they went through ordered maps, a step no longer
copies the handle maps, a filter that names no body is not copied, a segment wholly inside a region's
box is not clipped, and empty trees are shared. Release, 4-core cloud container, 201 rounds, medians
in ms, with the median of the per-round ratios to the first column (runs repeat within 1 to 2 points):

| Row (`bench_region_…`) | One region | Inside a grid's region | On the corner | Before, inside / corner |
|---|---|---|---|---|
| `rays_10k` | 8.20 | 8.40 (+2.5%) | 8.06 (−1.7%) | +15.2% / +9.3% |
| `projectiles_2k`, serial | 1.128 | 1.189 (+5.4%) | 1.187 (+5.6%) | +35.6% / +34.6% |
| `sweeps_2k`, 0.3 m ball | 4.37 | 4.39 (+0.4%) | 4.48 (+2.5%) | +5.5% / +6.8% |
| `overlaps_2k`, 3 m ball | 0.767 | 0.842 (+10.1%) | 0.859 (+12.3%) | +52.6% / +57.4% |
| `closest_2k` | 1.091 | 1.116 (+2.5%) | 1.129 (+3.6%) | +16.8% / +21.4% |
| `moves_1k`, whole city | 12.89 | 12.95 (+0.3%) | 13.36 (+3.6%) | +0.7% / +4.4% |
| `moves_at_centre_1k` | 5.88 | 5.92 (+0.8%) | 7.94 (+35.3%) | +0.9% / +46.5% |
| `record_16_x10`, step and record | 1.151 | 1.164 (+1.3%) | 1.218 (+6.1%) | +9.2% / +16.8% |
| `rewind_views_100` | 0.047 | 0.068 (+45.3%) | 0.147 (+212.5%) | +65.7% / +245.2% |
| `rewind_rays_500`, 150 players, serial | 0.252 | 0.275 (+8.0%) | 0.281 (+14.4%) | +13.5% / +22.2% |

The rows still over 5% are accepted (`reviews/physics-vehicles-recut-ruling.md`, 1): what is left is 30 to 46 ns a
query, 0.2 to 1 µs a view, and 2 µs for a move whose reach meets two regions. The rewound rays are
under the 0.3 ms hard limit and over the 0.15 ms target, as they are without a grid (PHYS-19).
Added test: `a_reused_slot_names_the_old_body_in_the_past_and_the_new_one_live`. A projectile batch's
order key is measured from the grid's anchor, the one place a world position becomes `f32` outside a
region's frame; it sets the order a batch runs in and never a result.

**Still open.**
- A move at a seam builds its merged view each time and allocates: mended by PHYS-52.
- Carried to VER-20 (the region rows on the reference machine) and NETC-10 (views at 150 players).

**Held by delegated review** (Decision Maker, 2026-12-19), `reviews/done-sweep/sweep9-ruling.md` row 8,
until the rows above were logged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### PHYS-06e Bodies across region edges, seams and the seam gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-06b, PHYS-06d | done |

**Goal.** Bodies move freely across region edges in a live world: a body leaving a region is
moved to its neighbour in the same tick with its pose re-based through `f64`; bodies in contact or
joined across an edge are simulated together in one region; ghosts make the neighbour's bodies in
the 64 m margin visible to detection. `step_subset` works across regions. The module's gate holds:
the seam property test with zero violations, and the region seam crossing at 200 km/h.

**Read first.** Module spec: "World, regions and coordinates" (the seam bullets), "Testing and
acceptance criteria" (the seam property row, the test scenes), "Risks" (region seams), invariants
2 and 4. `src/world.rs` (`step`, `step_subset` and its proxy search, `teleport_body`, the rewind
jump set), `src/ecs.rs`. The split paragraph's seam decision.

**Change.** `src/region.rs` (membership, transfer, ghosts), `src/world.rs`, `tests/seams.rs`
(new), the `region seam crossing` scene in `euc_verify_scenes` if the determinism checker lists
physics scenes there; the spec's Implementation status (and a note under "World, regions and
coordinates" naming the group rule, for a person to confirm) and `progress.md`.

**API.**

```rust
pub struct PhysicsStats { /* … */ pub transfers: u64, pub seam_groups: u32, pub split_groups: u32, pub ghosts: u32 }
```

**Steps.**
1. Membership, decided once per tick before the step, from the previous step's pairs and the
   joints: build seam groups (union-find over contact pairs and joints whose bodies sit in
   different regions, in body-handle order). A group's owner is the region of its lowest
   `BodyHandle`. A body not in a seam group belongs to the region holding its centre.
2. A group whose members are not all within the owner's core plus margin is split at the seam
   and counted in `split_groups`; its cross-seam pairs fall back to ghosts for that tick.
3. Transfers apply before the step in body-handle order: the body, its colliders and its
   joints move to the new region's backend with the pose re-based once through `WorldPos`
   (`f64`), velocities and sleep state unchanged, and the rewind buffer marks no jump (the
   pose is continuous).
4. Ghosts: each region's dynamic and kinematic bodies within `SEAM_MARGIN_M` of an edge appear
   in the neighbour as kinematic bodies with their current pose and velocity, rebuilt in place
   each tick from a pool. A ghost pair is detected but its contact force is not applied to the
   real body; the next tick's membership merges the pair into one group.
5. Joints: `create_joint` across regions moves the second body into the first's region (the
   group rule then keeps them together); PHYS-06a's refusal goes.
6. `step_subset`: listed bodies in several regions step region by region; the proxy search
   follows ghosts and seam groups so a listed body's reachable set is the same as in a world
   without a grid.
7. Events and `CollisionEvent` order stay as without regions; a pair never reports twice.

**Tests** (`tests/seams.rs`, scenes at 150 km).
- `seam_property_ballistic`: 10,000 seeded bodies in free flight (gravity, no contact) crossing
  region edges and corners at up to 100 m/s have exactly the pose of a reference with the same tick
  rule that stores its position as `f32` in the frame of the region holding it, over 600 ticks (the
  spec's Property row; zero violations), and stay within 2 cm on 256 m regions and 15 cm on 2,048 m
  of a position kept in `f64` (`reviews/phys06e-ruling.md`, ruling 2).
- `seam_crossing_at_200_kmh`: a box sliding on a batch floor across a seam at 55.6 m/s: no
  tunnelling, no impulse spike above the same run with no seam (rows of contact impulse per tick
  within 1%), and the same trajectory within 1e-4 m as a one-region run at a local origin on 256 m
  regions; on 2,048 m within the same slide as far from its origin with no seam, and 4e-4 m (ruling 4).
- `stack_straddling_a_seam_settles`: a 10-box stack centred on a seam drifts under 1 cm in 10 s
  and sleeps, as it does away from the seam.
- `joint_across_a_seam_keeps_both_bodies_together`.
- `group_too_large_for_a_margin_splits_and_is_counted`, and
  `loads_across_a_cut_sink_and_recover_without_being_thrown` (ruling 3).
- The tests of the ruling's point 5: a body on a static hook crossing both ways; a joint to a static
  of the next region; filters in views from before a crossing; crates on a long kinematic platform
  over a seam; a group that fits only another member's home; a restore under a sleeping pile.
- `seam_worlds_are_deterministic`: 2,000 bodies over a 4 × 4 region block, 1,000 ticks,
  identical hashes on 0, 1, 2 and 4 workers; snapshot at tick 300, restore, re-simulate:
  bit-identical (the Rollback row).
- `step_subset_across_a_seam_matches_a_one_region_world`.

**Settings.** None. (The margin stays the spec's constant; a person may ask for a setting.)

**Done when.** `cargo test -p euc_physics -p euc_gameplay -p euc_gameplay_net -p euc_netcode`;
the seam tests 20 times in a row; `cargo run -p xtask -- determinism`; `cargo run -p xtask -- ci`.

**Review.** Membership and transfers never depend on job timing or map order. No pair solved in
two regions in one tick (read the ghost filter). The `f64` re-base rounds once. Seam rules in the
spec are proposed text, not marked Decided.

**Built (review).** `src/world/seams.rs` (new) holds membership, transfers, ghosts and the merge of
events; `src/world/grid.rs` steps a grid world as "settle seams, step the regions in parallel,
finish"; `src/rewind.rs` ends a body's entry in one region and starts it in the next with no jump.
`create_joint` across regions moves the second body, `step_subset` works on a grid world, and
`PhysicsStats` has `transfers`, `seam_groups`, `split_groups` and `ghosts`. PHYS-06a's assertion that
a joint across regions is refused became one that the joint moves the second body. Tests: the seven
listed, and `events_across_a_seam_are_those_of_one_region`,
`a_loose_floor_holds_bodies_of_the_next_region`, `a_crossing_body_rewinds_without_a_jump` and
`a_body_state_restore_undoes_a_crossing`. The debug suite runs the property test with 1,000 bodies
and the determinism test with 200 bodies for 150 ticks (snapshot at 45); the listed sizes are the
ignored release tests `seam_property_ballistic_at_full_size` and
`seam_worlds_are_deterministic_at_full_size`, which pass. `euc_verify_scenes` lists no physics
scene, so no `region seam crossing` scene was added.

**Built (the review's fixes, `reviews/phys06e-ruling.md`).** Findings 1 to 6, each with a test that
fails on the code before it (run on that code; the third column is what it said):

| Finding | Fix | Test, and how it failed |
|---|---|---|
| 1, 2 | A static never moves for a joint. The joint lives in the other body's region and holds on to the static's copy there; `put_joints` hangs it again when the copy is remade or the static teleports, and `destroy_body` of the static takes it along | `a_body_on_a_static_hook_crosses_both_ways` (panic, "joined bodies move together"); `a_joint_never_moves_a_static` (the static had changed region) |
| 3 | `HandleMaps` keeps a region's former handles by engine body, and a past view's part picks the one that is in the view | `filters_name_a_crossed_body_in_a_rewound_view` (the excluded body was hit) |
| 4 | Kinematic bodies link nothing by touch and their copies are solid, in every region whose bodies they can touch; one that moves wakes such a region; `step_subset` holds what the copy can reach | `crates_ride_a_long_platform_over_a_seam` (a crate sank into the platform). `a_pusher_wakes_a_sleeping_crate_of_the_next_region` guards the new rule: the old code passed it by linking |
| 5 | Every member's home is tried, in handle order | `a_group_goes_to_whichever_members_region_fits` (split) |
| 6 | A restore queues a static only when it moves it | `a_restore_leaves_a_pile_asleep_on_a_static_of_the_next_region` (the pile woke) |

`hooks_and_platforms_are_deterministic` runs hooks and a sliding platform on 0 and 2 workers and
through a full restore. Findings 7 to 9 and rulings 1 to 4 are in the module spec ("The group rule"
and its limits, the Property row) and in the tests above.

**The step bench** (`tests/bench_seam_step.rs`; `cargo test --release -p euc_physics --test
bench_seam_step -- --ignored --nocapture`; medians a step of interleaved samples, no workers, on a
shared 4-vCPU 2.1 GHz Xeon). Findings 10 to 12 showed and were fixed: links are looked for by cell on
x and z and from awake bodies, a sleeping body no awake one can meet seeds no search, joints and
touching pairs are found by body, and a contact known to be over the impact threshold is not looked
up again.

| Scene | No grid | Grid before | Grid now |
|---|---|---|---|
| `field_4k`: 4,000 awake bodies, few near the edge | 8.40 ms | 8.98 ms (+14%) | 8.87 ms (+9%) |
| `crossings`: that, 1,000 joints, 64 balls flying to and fro over the edge (about 7 crossings a step) | 10.54 ms | 13.93 ms (+33%) | 13.64 ms (+26%) |
| `sleeping_pile`: 2,000 bodies asleep in a wall on the edge, one awake | 0.027 ms | 8.04 ms | 0.19 ms |
| `line_2k`: 2,000 awake bodies along an x edge | 6.75 ms | 16.29 ms (+145%) | 9.45 ms (+39%) |

The percentages are medians of each round's ratio, "before" against that run's own no-grid times.
What is left in `line_2k` and `crossings` is mostly the regions' own step with 2,000 and 1,517 copies
in it. All transfers of a step in `crossings` take about 0.12 ms, the copy of the handle maps
included (the one part of finding 12 that stays: PHYS-54). `bench_region_queries` is no slower,
within its noise, against the code before: in 4 interleaved runs the city's queries and moves moved
by -1.0% to +2.6%, where the no-grid rows, whose code did not change, moved by up to 2.0%; in 10
interleaved runs recording moved by +1.8% inside a region and +2.3% on a corner, and views and
rewound rays by -4.9% to +0.8%.
**Where it differs from the steps.**
- Step 1: a pair across an edge joins a group when its swept boxes meet for the coming tick, not
  from the previous step's pairs, so no contact goes a tick unsolved. The group is simulated in the
  region that holds all its centres when there is one, and otherwise by the ruling's order; a
  wholly sleeping group is not moved.
- Step 2: a split group's contacts across the cut stay unsolved for as long as it is split, not for
  one tick. Joined bodies are never cut apart, so a jointed cluster longer than the margin stays
  whole and counts in `beyond_margin`.
- Step 3: the backend's warm-start impulses and its sleep timer are private to it and are not
  carried; a body may sleep up to `sleep_time_s` later after a crossing.
- Step 4: a kinematic body's copies are solid (ruling 1b). Loose static bodies are also copied,
  solid, into the neighbours they reach. Without that a body in a group past the edge has no floor.

**Measured against the test list.**
- `seam_property_ballistic`: exactly 0.0 m against a reference with the same tick rule that stores its
  position as the world does, `f32` in the frame of the region that holds it (10,000 bodies, 600
  ticks; 22,948 crossings on 256 m regions, 2,465 on 2,048 m). Against a position kept in `f64` the
  end differs by 1.3 cm and 10.3 cm. One tick alone differs by up to 2.2e-4 m with no crossing, and
  one `f32` step 1 km out is 6e-5 m, so 1e-5 m cannot hold against an `f64` position.
- `seam_crossing_at_200_kmh`: impulse per tick within 0.55% (bound 1%). The path is within 9.73e-5 m
  over the first 100 ticks on 256 m regions, 31 m past the seam, where the test holds the listed
  1e-4 m; over all 150 ticks it is 1.41e-4 m (held to 2e-4 m). On 2,048 m regions it is 2.67e-4 m,
  and the test holds it to the same slide as far from the origin with no seam (3.89e-4 m) and to
  4e-4 m.
- `loads_across_a_cut_sink_and_recover_without_being_thrown`: a crate on a slab of its own region
  sinks 1.7 mm. One on a slab the other region holds sinks 0.20 m in 12 ticks and is back on top, to
  0.5 mm, once the row fits one region, never faster than 0.22 m/s. In 120 ticks it goes down the
  slab's whole 1 m to the floor and does **not** come back up: the slab ends up resting on it, with
  nothing faster than 1.25 m/s and everything at rest. PHYS-53 owns it.
- `stack_straddling_a_seam_settles`: 5.5 mm sideways, 5.7 mm away from the seam. The stack also
  settles about 2.4 cm downwards in its first second, on and off the seam alike; the 1 cm bound is
  held on the sideways drift and on all movement after that second.

**Still open** (the group rule, the Property row and unsolved contacts across a cut are ruled:
`reviews/phys06e-ruling.md`, 1 to 3):
- Contacts across a cut, and joined clusters longer than the margin: PHYS-53.
- A moving ghost can wake a sleeping body beside it when their layers do not collide.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### In-house narrowphase, split (was PHYS-09)

PHYS-09 (P4, XL) was split on 2026-12-23 (`reviews/physics-vehicles-recut-ruling.md`, 4) into PHYS-09a,
PHYS-09b and PHYS-09c. `MPSN` version 3, the warm-start section, moved to PHYS-10e, which built it. The mover and scene queries do not switch over in any of the three.

### PHYS-09a Narrowphase kernel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | — | done |

**Goal.** One pure function that says where two convex shapes touch, right in the cases parry gets
wrong, as exact a kilometre from the region's origin as at it, and with contact points whose ids last
from tick to tick, so PHYS-09b and PHYS-09c have something to build on.

**Read first.** [physics.md](../../modules/simulation/physics.md): "Collision detection", "Determinism",
and PHYS-22, 24, 26, 30, 31 and 32 under Implementation status, which say where parry's answers are
wrong. `reviews/physics-vehicles-recut-ruling.md`, 4. PHYS-09b and PHYS-09c, the callers.

**Change.** New files only: `src/narrow.rs`, `src/narrow/` and `tests/narrow_alloc.rs`. `lib.rs` names
the module and `Cargo.toml` the test. Nothing in the step, the queries or the mover calls it.

**API.** All crate-private: `contact(&Convex, &Placement, &Convex, &Placement, prediction, &mut Scratch)
-> Option<Contact>`; `Convex::{Sphere, Capsule, Box, Cylinder, Triangle, Hull}`; `Hull::new(vertices,
triangles)`; `Contact { normal, points() }`; `ContactPoint { on_a, on_b, gap, feature }`; `FeatureId`.
No parry or rapier type in it.

**Steps.**
1. Shapes as a sharp core and a radius. A ball is a point and a capsule a segment, so a rounded shape
   needs no overlap search until its core is reached.
2. Closed forms: a ball against anything but a hull, and two capsules.
3. GJK between cores that are apart, with a proof of its error each step.
4. Overlapping cores: separating axes for segments, triangles and boxes, EPA for cylinders and hulls.
5. Contact points: clip the two parts that face each other along the normal, name each point by the
   feature of each shape, and keep four.
6. A hull's triangles merged into flat faces when it is made.

**Tests.** In `src/narrow/tests/` unless named:
- `matrix.rs`, against an `f64` reference that shares none of the kernel's searches, seven kinds of shape
  both ways round: `every_pair_matches_the_reference`,
  `every_pair_with_a_flat_or_cooked_shape_matches_the_reference`,
  `every_pair_a_kilometre_out_matches_the_reference`,
  `every_flat_or_cooked_pair_a_kilometre_out_matches_the_reference`,
  `a_shape_deep_inside_another_is_pushed_all_the_way_out`. `EUC_NARROW_CASES` sets the cases a
  pair (100 by default). Where the kernel finds no contact the deep test has the reference find the two
  apart, and it asks for a least count of overlaps. Points between two flat-sided shapes are held to
  their surfaces from both sides. Every pair of kinds has a random stream of its own, so more cases always
  include fewer. A guard bounds how many overlap searches end before their bounds meet ("Done when"), and a wrong
  answer is reported before that is. `a_corner_near_a_cylinders_axis_takes_the_shortest_way_out` is the
  case that showed the search at fault. `near_a_cylinders_axis_the_push_is_the_least_there_is` puts every
  kind and regular prisms of 3 to 20 sides 1e-7 to 0.02 m off a cylinder's axis and 1e-6 to 0.3 rad off
  parallel with it, both ways round.
- `parry.rs`: `where_parry_disagrees_the_reference_sides_with_the_kernel`.
- `closed_forms.rs`: `level_capsules_part_sideways` (PHYS-22),
  `a_capsules_skin_over_an_edge_or_corner_is_pushed_straight_off_it` (PHYS-24, 30, 31),
  `a_capsule_in_an_upright_pillar_takes_the_shortest_way_out` (PHYS-26),
  `balls_touch_along_the_line_between_them`, `crossed_capsules_part_square_to_both`,
  `upright_cylinders_part_by_their_sides_ends_or_rims`, `a_cylinder_on_its_side_and_a_ball_on_its_rim`,
  `a_leaning_cylinders_rim_against_the_ground`, `boxes_part_by_face_edge_and_corner`,
  `a_small_box_on_five_kilometres_of_ground`,
  `triangles_side_by_side_crossing_and_flat_on_each_other`.
- `points.rs`: `a_face_on_a_face_is_held_at_the_corners_of_what_they_share`,
  `a_cylinders_end_is_held_by_four_points_of_its_rim`,
  `only_points_within_the_prediction_are_kept_and_the_nearest_always_is`,
  `ids_last_while_the_same_parts_touch`, `the_answer_does_not_depend_on_where_the_pair_is`,
  `either_order_finds_the_same_gap_and_the_opposite_normal`, `a_used_scratch_changes_nothing`,
  `the_bits_are_the_golden_ones`, `degenerate_shapes_and_places_answer_or_refuse`.
- `hulls.rs`: `a_boxs_triangles_merge_into_six_faces`, `turned_and_rounded_corners_still_merge`,
  `bad_hulls_are_refused`, `a_box_and_its_hull_have_the_same_contacts`.
- `tests/narrow_alloc.rs`: every pair allocates nothing once the scratch is made; with
  `EUC_NARROW_BENCH=1` it times them.

**Settings.** None. The prediction distance is the caller's.

**Done when.** The tests pass. The gap is held to 1e-6 m and the points to 1e-5 m, the queries' own bar,
for every pair, deep in each other or not, but for the gap of a cylinder with a cylinder or capsule near its
axis: 1e-5 m (`reviews/height-field-rays-epa-ruling.md`, A2). An overlap search that ends before its bounds meet
is held to the same bars. How many do is bounded by a **regression guard over the random matrices**
(`reviews/exact-sweeps-midphase-ruling.md`, B5), set by what those matrices did:

| Pair | Shapes | Searches, of `n` cases a pair | Bounds apart |
|---|---|---|---|
| cylinder with cylinder or capsule | near touching | 1 + n/2,000 | 1e-3 m |
| cylinder with cylinder or capsule | one inside the other | 1 + n/10 | 5e-3 m |
| cylinder with triangle | one inside the other | 1 + n/2,000 | 1e-3 m |
| any other, in these matrices | either | none | — |

It says nothing of other cases. Any shape with a corner or many sides near a cylinder's axis may end early, as
prisms and triangles do in the near-axis rows. **Limit:** a hull of more than 20 sides within 5 cm of a cylinder's
axis may be pushed out up to 1e-4 m further than the least; the rows hold prisms of 21 to 127 sides to that, and
PHYS-09c brings it to 1e-6 m.

**Review.** A solver-side algorithm, so a person's review (the spec's "Human review required"). That no
bar hides a wrong normal; that the reference is independent; that ids do not flicker at rest.

**Built.** `src/narrow.rs` is the entry, and under `src/narrow/`: `analytic.rs` closed forms,
`gjk.rs`, `sat.rs`, `epa.rs`, `manifold.rs` the contact points, `hull.rs`, `shape.rs` and `vec.rs`;
`probe.rs` runs it for the allocation test and is built only with `test-faults`.
- **Numbers.** `f32` in and out, `f64` inside, in shape A's own axes about its origin. A pair moved
  1.5 km by a whole number of steps gives the same bits. Points come back in each shape's own frame, so
  they lose nothing far out. Only `+ - * /`, comparisons and `sqrt`; debug and release give one golden.
- **Accuracy.** Release, 5,000 random contacts of each of the 49 ordered pairs at the region's origin
  and again 1.4 km out, 490,000 in all, resting, turned, a hair off parallel, up to 0.4 m deep: the gap
  is within 5e-7 m of the truth, that worst being two boxes, where a face is preferred to an edge
  direction by 5e-7 m, and within 2.1e-7 m for every other pair. A point is within 6.2e-6 m of its
  shapes and its gap for cylinders and 2e-7 m for the rest. An overlap's push is the least there is to
  the same bar.
- **parry.** 67,488 contacts within 0.1 m, called a disagreement past 1e-4 m of gap or 1e-2 of normal.
  parry differs in 2,163, and the reference sides with the kernel in every one. In the table, "none" is
  no contact found, "wrong" is off the truth by more than 1e-4 m in its gap or in what its normal
  parts, and "tie" is another way out as short. Pairs not listed agree everywhere.

  | Pair | Contacts | None | Wrong | Tie | parry's worst error (m) |
  |---|---|---|---|---|---|
  | capsule, capsule | 2,284 | 2 | 400 | 38 | 0.98 |
  | capsule, box | 2,173 | 1 | 98 | 42 | 1.20 |
  | box, box | 2,034 | 0 | 29 | 0 | 0.03 |
  | capsule, cylinder | 2,573 | 0 | 250 | 28 | 1.50 |
  | box, cylinder | 2,218 | 1 | 47 | 17 | 1.60 |
  | cylinder, cylinder | 2,620 | 2 | 141 | 35 | 1.80 |
  | capsule, triangle | 1,643 | 0 | 182 | 75 | 0.0097 |
  | cylinder, triangle | 2,149 | 0 | 102 | 47 | 0.0075 |
  | ball, hull | 3,643 | 0 | 2 | 0 | 0.0006 |
  | capsule, hull | 2,389 | 0 | 120 | 87 | 0.0087 |
  | box, hull | 2,292 | 0 | 1 | 0 | 0.0042 |
  | cylinder, hull | 2,808 | 1 | 69 | 34 | 0.0057 |
  | ball, box hull | 2,839 | 0 | 0 | 1 | — |
  | capsule, box hull | 2,213 | 0 | 92 | 35 | 3.40 |
  | box, box hull | 1,973 | 0 | 32 | 0 | 3.10 |
  | cylinder, box hull | 2,318 | 1 | 42 | 24 | 2.00 |
  | box hull, box hull | 2,017 | 0 | 85 | 0 | 1.80 |
- **Cost.** The same VM (family 6 model 207 stepping 2, 2.1 GHz, shared, load 3), one thread, median of
  21 rounds, resting flat and lying any way round: box on box 0.71 and 0.78 µs; capsule on box 0.31 and
  0.61; ball on box 0.21 and 0.19; box on triangle 0.51 and 0.77; box on an 8-corner hull 2.8 and 4.7;
  two 40-corner hulls 9.1 and 12; cylinder on box 3.3 and 13; two cylinders 4.2 and 28. No row asks for
  these; PHYS-09c's step does.
- **What had to be fixed on the way.** Runs of 100,000 contacts and more found GJK stalling on a cylinder's
  rim, a handful of contacts up to 7.5 cm off, because its corners there are nearly one point: it now
  carries on from the point it has. Two capsules whose cores all but cross took their direction from
  rounding, 4e-5 m off: they now part square to both. EPA's surface stopped being closed on slivers and grew without end: a step now removes
  one connected patch, and ends the search if the surface is not closed.

**Where it differs from the scope.**
- It reuses none of the capsule or precise-contact code: both speak parry's types, and the mover's proofs
  need what the kernel does not give.
- `euc_math::det` is not called, since nothing here needs a transcendental.
- `Triangle` is two-sided. Which side of a mesh is solid, and internal edges, are PHYS-09b's.
- A shape with no size (a flat box, a triangle with no area) is no contact.

Limits: a cylinder's end is clipped as a 16-sided outline, so its points span up to 2% of the radius
less than the real one, though each is on it, and which four are kept may change as it rocks. What is
near a cylinder's axis, another round shape on nearly the same one above all, has almost the same way out
all round, so the search uses up its 256 steps and does not prove its answer. That answer is held to the bars by
the tests, not by a proof. Such a search takes 0.5 to 0.8 ms (below). EPA starts afresh every
call; keeping last tick's normal is PHYS-09c's to add.

**The algorithms review** (`reviews/destruction-kernel-ruling.md`, C) is the one the module spec asks a
person for, delegated. Findings 1 to 4 are carried out, and finding 5 is PHYS-09c's:
- An overlap search that ends before its bounds meet is counted, with the widest they were apart
  (`Scratch::unproven`); `narrow_alloc` prints it. No arithmetic changed, and the golden bits are the same.
- The release matrix run again, 5,000 cases a pair, every bar held; the second review below replaces its
  numbers for overlaps deep inside. 490,000 contacts near touching: the
  gap within 4.6e-7 m, a point within 6.2e-6 m, no search unproven. 245,000 deep cases, 235,994 of them
  overlaps and the rest shown apart by the reference: outside the nested round pairs the push is within
  4.9e-7 m, a point within 2e-7 m, and no search is unproven. The nested ones have 1,043 unproven of
  15,000, their bounds up to 2.8e-3 m apart, though the push itself is within 8.3e-6 m of the reference's.

**The searches that end early** (`reviews/exact-sweeps-midphase-ruling.md`, B5). That "no search is
unproven" near touching held at 5,000 cases a pair and not at 3,000, since one random stream was shared by
all pairs, so another count drew other shapes.
- **At 3,000 cases** on 564a23e5d and on PHYS-09b alike three searches failed the test. All three stopped at
  the step limit, on axes parallel to within 7e-4 rad; "over the least" is by a scan of the ways round the
  cylinder that uses neither the kernel's search nor the reference's:

  | Pair | Overlap | Bounds apart | Push over the least |
  |---|---|---|---|
  | capsule, cylinder | 0.338 m | 1.3e-6 m | 6.0e-9 m |
  | cylinder, cylinder | 0.333 m | 4.0e-4 m | under 1.5e-8 m |
  | capsule, cylinder | 0.224 m | 8.3e-5 m | under 1e-8 m |

  At 5,000 none ended early on either.
- **With a stream a pair** one search ends early at 3,000 and at 5,000 cases a pair and nine at 20,000, of
  1,960,000 contacts, all cylinders with cylinders or capsules, at most three to a pair, their bounds up to
  2.3e-4 m apart and their pushes within 1.5e-8 m of the least.
- **Deep inside, the search was at fault.** A triangle with a corner 5 mm off a cylinder's axis was pushed
  1.1e-6 m over the least, past the bar. At 20,000 cases a pair two nested cylinders were pushed up to
  2.8e-5 m over it, past even the 1e-5 m they were allowed. The 128 steps went evenly round the cylinder,
  which leaves the best way tried up to a fortieth of a radian from the best there is.
- **The fix, which changes the kernel's arithmetic.** A search that uses up its 128 steps takes up to 128
  more, on the faces within 0.1 rad of the best way so far. Every other search, and every golden bit, is as
  it was. Over 840,000 deep cases of the pairs with a cylinder no push is over 2e-7 m more than one with
  400 steps more finds. 48 steps left one 2.0e-6 m over.
- **Release, on the fix.** Near touching, 1,960,000 contacts: the gap within 4.9e-7 m, a point within
  3.9e-6 m. Deep, 5,000 a pair, 245,000 cases: every pair's gap within 5.0e-7 m and its points within
  2.0e-7 m, nested round pairs, which had points up to 5.4e-4 m off, included. At 20,000 a pair, 980,000 cases, they are within 5.4e-7 m and 2.0e-7 m. The looser bars for those
  pairs are gone. 1,044 of the 5,000-case searches end early, 1,042 of them nested round pairs, their bounds
  up to 2.7e-3 m apart.

**The least push elsewhere** (`reviews/height-field-rays-epa-ruling.md`, A). The last 128 steps looked only near
the best way so far, so a search could miss a lower push further round.
- **The fix, which changes the kernel's arithmetic** for searches that use up their first 128 steps, and no other;
  every golden bit is the same. When the least near one way is found, or nothing near it can be better, the
  steps go on to the next-best way tried, within the same 128. That mended the prisms but not triangles with a
  corner near the axis (up to 2.1e-5 m over the least): their push has one shallow low point, which facets are too
  slow to follow. So, **beyond the ruling's text**, each way tried is first followed down the cylinder's side in
  closed form (`down_the_side`): straight from the axis through the last point to leave, or square to the edge
  between two that leave together.
- **The reference was short too.** Its search over every direction stopped up to 5.3 mm above the least push for a
  cylinder and a flat-sided shape, which hides a kernel push that is as far over. For a cylinder with anything else it
  now goes through every piece of the boundary of the two's difference, each a scan of one turn
  (`least_push_by_pieces`). Two cylinders have those pieces and the old search, since a rim against a rim has two
  turns.
- **Near an axis, release.** 10,000 cases a row for capsules, boxes, hulls, triangles and prisms, 5,000 for the rest, both
  ways round: the gap within 6.4e-7 m for a capsule, 3.4e-7 m for any other, a point within 6.6e-6 m. Of 5,000 a row, about 3,300
  capsules, 2,800 cylinders, 1,200 triangles and 400 prisms end early, bounds up to 3.4e-3 m apart, and no
  ball, box or random hull does. On the kernel before, 60 cases a row had 8 over the bar, prisms by up to 2.5e-5 m.
- **The random matrices again, release**, on the stronger reference:

  | Matrix | Cases | Gap within | Points within | End early |
  |---|---|---|---|---|
  | near touching, 5,000 a pair | 490,000 | 4.6e-7 m | 3.9e-6 m | 1 |
  | near touching, 20,000 a pair | 1,960,000 | 4.9e-7 m | 3.9e-6 m | 9 |
  | deep, 5,000 a pair | 245,000 | 5.0e-7 m | 2.0e-7 m | 1,044 |
  | deep, 20,000 a pair | 980,000 | 5.4e-7 m | 2.0e-7 m | 4,324 |
- **Cost** of a search that ends early, median, before and now in turn on the shared VM: a capsule 0.45 to 0.52 ms, a cylinder
  0.60 to 0.78 ms, a triangle 0.57 to 0.60 ms, a prism 0.28 to 0.52 ms. One that proves its answer costs what it did.

**Spec.** Task slicing step 11.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### PHYS-09b Midphase pairs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-09a | done |

**Goal.** Contacts of triangle meshes, height fields and compounds, on PHYS-09a's kernel: a floor in
pieces holds a body as one slab does, with nothing to trip on where the pieces meet, and with points
whose names last from tick to tick.

**Read first.** PHYS-09a above, its Built and its limits. "Collision detection" in
[physics.md](../../modules/simulation/physics.md). `reviews/physics-vehicles-recut-ruling.md`, 4, and
`reviews/destruction-kernel-ruling.md`, C.

**Change.** New files under `src/narrow/`: `tree.rs`, `surface.rs`, `compound.rs`, `facing.rs`,
`midphase.rs`. `manifold.rs` and `shape.rs` gain what those need and `narrow.rs` the exports; the kernel's
arithmetic and golden bits stay. `probe.rs` and `tests/narrow_alloc.rs` gain the composites. Nothing in
the step, the queries or the mover calls it.

**API.** All crate-private: `contacts(&Shape, &Placement, &Shape, &Placement, prediction, &mut Scratch)
-> &[Patch]`; `Shape::{Convex, Mesh, Field, Compound}`; `Mesh::new(vertices, triangles)`;
`Field::new(rows, cols, heights, size, holes)`; `Compound::new(pieces)` with `Piece`; `SurfaceError`;
`Patch { normal, points() }`; `PatchPoint { point, parts }`. A point's name is its two parts and two
features.

**Steps.**
1. A box tree over triangles and pieces; a height field's cells by their place, with the least and
   greatest height of each block of 16 by 16 cells.
2. The kernel on each pair of parts whose boxes meet.
3. One-sided surfaces, and which ways an edge or corner may push, given what lies beside it.
4. Compound pieces that meet flush.
5. Contacts on one flat gathered into one patch of at most four points.

**Tests.** In `src/narrow/tests/` unless named; `EUC_NARROW_CASES` sets the count.
- `composites.rs`: `a_closed_mesh_touches_as_the_solid_it_bounds`, `a_box_in_pieces_touches_as_one`,
  `a_height_field_is_the_mesh_of_its_triangles`,
  `every_composite_pair_finds_the_nearest_of_its_parts` (the shape matrix's composite rows).
- `edges.rs`: `a_floor_in_pieces_is_as_smooth_as_a_slab`, `a_step_is_felt_by_its_riser`,
  `a_wall_and_a_lip_of_a_compound_are_felt`, `the_bottom_of_a_valley_is_two_slopes`,
  `surfaces_push_out_of_their_fronts_only`, `a_ball_crosses_from_tile_to_tile`,
  `a_box_over_two_tiles_is_held_as_by_one_field`, `what_sinks_into_the_ground_is_pushed_up`,
  `names_last_while_the_same_parts_touch`.
- `composite_bits.rs`: `the_composite_bits_are_the_golden_ones` (also 1.5 km out, and with a used
  scratch), `two_convex_shapes_are_the_kernels`, `bad_surfaces_and_compounds_are_refused`,
  `degenerate_triangles_and_places_give_nothing`.
- `tests/narrow_alloc.rs`: five grounds under nine shapes allocate nothing once warm, and nor does a flat
  box 2, 5, 10 or 15 m wide on each, which is over up to 1,900 triangles; with `EUC_NARROW_BENCH=1` it
  times them.

**Settings.** None. The prediction distance is the caller's.

**Done when.** The tests pass: no contact on an inner edge of a flat floor tilts by more than 1e-3 or is
off by more than 1e-4 m, a composite's gap is that of its nearest part, and a body at rest keeps its
points' names.

**Review.** A solver-side algorithm, so a person's review (the spec's "Human review required"). That no
real edge, step or wall is smoothed away with the ghosts; that the limits below are the right ones to
leave to PHYS-09c.

**Built.** `contacts` walks A's parts near B, then B's near each, and
runs the kernel on every pair.
- **Surfaces.** A mesh or height field is solid behind its triangles: none pushes backwards, and none
  pushes a shape whose middle is past it. A mesh's corners in the same place are one, so a texture seam
  is no edge. Along the way the kernel would push, the triangles round that edge or corner are looked at:
  if one rises farther that way, the contact is taken again along the least push that nothing beside it
  stands in, and dropped if a neighbour's contact clears it.
- **Borders.** A mesh's open rim and a height field's holes are real edges. A height field's outer border
  is taken to go on level, so two tiles side by side have no ghost between them.
- **Compounds.** A contact that pushes into the piece beside it is taken again off a flat of either piece,
  a neighbour's way, or a pair of edges, if that is no more than twice the deepest push.
- **Patches.** Contacts with normals within 1e-4 on planes within 1e-4 m are one patch of up to four
  points, chosen from its corners, which do not flicker as the deepest point does.
- **No ghosts.** Release, 3,000 places of each of six shapes on a height field, a mesh and flush tiles,
  54,000 in all, from 15 mm deep to 20 mm clear, half of them near a line between cells, the floor turned
  any way: always one patch, tilted by at most 1.0e-5 on surfaces and 4.5e-5 on tiles, its gap within
  1.0e-5 m of one slab's.
- **Against solids.** Release, 100,000 a shape: a closed mesh, to 5 cm deep, and a box of eight flush
  boxes, to 1 cm deep, have the solid's gap within 1.0e-5 m, but for 2 cases of the cut box against box
  hulls, pushed up to 0.54 mm more than the whole box is. A height field and the mesh of its triangles,
  with and without holes, agree in all but 478 of 95,320, where an `f32` corner decides between edges as
  near.
- **Composite rows.** 50 ordered pairs of a mesh, height field or compound with each convex shape and each
  other, at least 300 touching in each: the gap is within 4.5e-6 m of the nearest part's.
- **Names.** Cubes and box hulls rocking by 1e-4 rad keep every name for 100 ticks on a height field, a
  mesh and tiles, and by 1e-5 rad over a table's rim. No two points have one name.
- **Bits.** One golden in debug and release, the same 1.5 km out and with a used scratch. No allocation
  once warm, in 45 pairs of ground and shape. No `unsafe`.
- **Cost.** The VM of PHYS-09a (shared, load 2), one thread, median of 21 rounds, resting flat and any way
  round, in µs, on cells of half a metre, so a one-metre box is over up to 18 triangles:

  | On | Ball | Box | Cylinder | 40-corner hull |
  |---|---|---|---|---|
  | rough height field | 3.0, 3.1 | 15, 30 | 45, 156 | 44, 213 |
  | rough mesh | 5.6, 4.3 | 26, 39 | 60, 195 | 61, 262 |
  | flush boxes | 5.2, 12 | 41, 143 | 59, 211 | 94, 252 |

  No row asks for these; PHYS-09c's step does.
- **Cost of a wide body.** The same VM and run, a flat box of each width resting level, in µs. The time
  grows faster than the contacts, towards their square, since `gather_patches` and `is_cleared` hold each
  against the rest: from 10 m to 15 m is 2.25 times the ground and up to 3.9 times the time. PHYS-09c
  mends it.

  | On half-metre cells | 2 m | 5 m | 10 m | 15 m |
  |---|---|---|---|---|
  | level height field | 47 | 259 | 1,396 | 4,722 |
  | rough height field | 41 | 224 | 1,171 | 3,878 |
  | level mesh | 50 | 260 | 1,387 | 4,663 |
  | rough mesh | 43 | 216 | 1,059 | 4,137 |
  | flush boxes | 113 | 601 | 2,367 | 5,574 |

**Where it differs from the spec's text.**
- The trees are binary, unquantised and built when a shape is made, not the cooked 4-wide, 16-byte ones,
  so format version 2's midphase sections are not added. A height field has one level of blocks in place
  of a quadtree. Both change speed and loading, not contacts.
- parry's meshes are two-sided and these are not. A mesh wound inside out, or a wall of one sheet hit from
  behind, stops holding when PHYS-09c switches over. A sheet with both windings holds from both sides.
- With a surface on a surface, A's is the solid and B's triangles are two-sided sheets. Two height fields
  never touch. B is judged by the middle of its box, as nothing says where a sheet is, so a mesh ring
  round a mesh post loses its overlap: that middle is inside the post. PHYS-09c refuses a mesh on a
  dynamic body, so no moving ring is one.

Limits:
- Only parts of one shape know each other. Flush pieces that are separate colliders, two meshes side by
  side, and a mesh whose triangles meet part way along an edge can still trip a body.
- Two height field tiles that meet at a ridge push along their own slopes, not off the ridge: over a ridge
  of 17° a side a box is pushed up to 1.2 mm more than one field would. A ball or capsule is not.
- Something deep is pushed out some way, but not always the shortest. Over level ground, a ridge and a
  hollow a box, a capsule and a ball are pushed back up from 16 cm. In a closed mesh deeper than about
  8 cm the triangle it should leave by may not be reached, and its contact may be missing.
- Where the outlines of two flats share more than four corners, which four are kept may change as the body
  rocks, as in PHYS-09a.
- A corner shared by several triangles moves between them, and so changes its name, as a body slides from
  one to the next.

**The algorithm review** (`reviews/exact-sweeps-midphase-ruling.md`, B) is the one the module spec asks a
person for, delegated. The design passes.
- Finding 1 is measured above, and its fix is PHYS-09c's. Finding 2: the sorts are unstable with every tie
  broken, so more than about 1,000 contacts allocate nothing; the 15 m box failed before. Finding 3 is
  stated above. Finding 4 is PHYS-09a's test, which now reports wrong answers before early ends. The
  golden bits are unchanged.
- Both questions are ruled: two-sided meshes are PHYS-09c's first step, and seams between separate
  colliders are PHYS-09d.
- Accepted: 0.54 mm too far in 2 of 100,000, and 211 µs for a cylinder any way round on flush boxes.

**Spec.** Task slicing step 11.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### PHYS-09c In-house detection in the step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-06e, PHYS-09a, PHYS-09b | done |

**Scope.** The step's contacts come from PHYS-09a and PHYS-09b, per region, with persistent
manifolds, behind an internal switch for tests and A/B runs. `physics.backend` keeps `rapier` as its
only live value until PHYS-10 and PHYS-11 land. Any dead-code allowance PHYS-09a needed goes.

**Ruled** (`reviews/destruction-kernel-ruling.md`, C):
- **Hulls.** `euc_physics` builds `narrow::Hull` once, at registration, shared by content hash: a cooked
  hull from its stored triangles, bare points from the hull the backend already built. A hull it refuses
  is refused at registration. PHYS-11b names a replacement for the backend's hull builder before the
  backend goes (it did: parry's own).
- **Warm start.** Last tick's normal is one extra seed direction for EPA, kept in the manifold and in full
  snapshots. A full restore gives the same bits. A warm answer is within 1e-6 m of a cold one, and for nested
  round pairs within 1e-5 m; the normals may differ. Points are matched by position when ids differ, and points already held are
  preferred.

**Ruled** (`reviews/exact-sweeps-midphase-ruling.md`, B):
1. **Two-sided meshes, the first step.** A closed mesh wound outwards is one-sided. Any other gets both
   windings, so an open sheet or one wound inside out holds from both sides, as the backend's does. Content
   may opt in to one-sided. Height fields stay solid below.
2. **Seams between separate colliders** are PHYS-09d's, not this package's.
3. **A mesh on a mesh** keeps A solid and B two-sided. A mesh on a dynamic body is refused, with an error
   that points to compounds.
4. **Limits.**
   - A closed mesh always has a contact that pushes a body out while the body's middle is in front of it.
     PHYS-09b may miss the triangle to leave by past about 8 cm; that must be fixed here.
   - Names over a rim change as a body rocks, so impulses are carried by position; a test rocks bodies over
     one at 1e-3 rad.
   - `bench_city_step` is measured with in-house detection, the contacts of pairs that have not moved are
     used again, and the numbers are reported before PHYS-10 starts.
   - From finding 1, `gather_patches` and `is_cleared` stop growing with the square of the contacts. The
     measure is PHYS-09b's table of wide bodies: a 10 m box on half-metre cells takes 1.1 to 2.4 ms.

**Ruled** (`reviews/height-field-rays-epa-ruling.md`, A5). Measure a step with 20 round bodies nested in cylinders,
cold and warm, and try ending the overlap search when its bounds are 1e-6 m apart. The warm start's bars above
hold either way.

**Ruled** (`reviews/rays-kernel-seams-handling-ruling.md`, A). For a hull near a cylinder's axis the overlap search
tries every edge of the hull's outline seen along that axis. Then the 1e-4 m bar of prisms with 21 to 127 sides
comes down to 1e-6 m. With 20 bodies nested in cylinders, hulls of 32 sides among them, detection adds at most
2 ms a warm step; the cold step is reported too.

**Finding 5 of `reviews/destruction-kernel-ruling.md`, C.** Equal boxes stacked corner on corner can swap
point ids on 1e-8 m of jitter. Matching by position must carry their impulses through it; a test stacks
them so.

**Also.** Count what `Scratch::unproven` counts in the step's diagnostics.

**Built.** `src/detect.rs` is the backend's query dispatcher for a world whose description sets
`in_house_detection`: hidden from the docs, off by default and no setting. With the `test-faults` feature,
`EUC_PHYSICS_DETECTION=in-house` turns it on for a whole test run. The backend keeps its broad phase, pairs,
solver and events; sensors and its own sweeps still go to parry. Its contact clustering is off in such a
world, as the kernel's patches are already one for each flat.
- **Shapes.** `Shapes` holds the kernel's form of each hull, mesh, height field and compound, made when a
  collider is attached, shared by content hash and by a grid's regions, and dropped when no collider has it.
  Cooked hulls, loose or in a static batch, keep their stored triangles. What the kernel refuses is refused then.
- **From tick to tick.** The backend's contact pair holds the pose it was last asked at and the patches found
  there, so a full snapshot has them. A pair that has not moved is not worked out again. Otherwise last
  tick's way out is tried first and its points are preferred.
- **Impulses** go to the point of the same name, else to the nearest one left within 1 cm on either body whose
  normal is within 26 degrees.
- **Meshes.** `Mesh::from_content` leaves a closed mesh wound outwards one-sided and gives every other piece
  its backs. A mesh or height field on a dynamic or frozen body is refused, pointing to compounds, unless it is a
  sensor: when attached, and by the calls that make, swap and detach many at once, before they change anything.
- **Kernel changes.** The overlap search tries every edge of a hull's outline along a cylinder's axis, and prisms
  of 21 to 127 sides are held to 1e-6 m. A triangle that finds the least push but no point to push at is kept in
  hand and used when nothing else pushes, which closes the 8 cm limit. `is_cleared` and `gather_patches` sort
  instead of comparing all with all. Among points as deep as each other, to 5e-7 m, the outermost is
  taken first: on equal boxes the crossing of two edges that lie along each other was as deep as a corner and
  wandered. Both golden hashes changed with these and were recorded again, the same in debug and release.
- `PhysicsStats::unproven_pushes` counts the overlap searches that ended before their proof.

**Measured** (4-core cloud VM, release; reported before PHYS-10, as ruled).

| Bench | Backend's detection | In-house |
|---|---|---|
| `bench_city_step`, 2,500 awake, 900 asleep | 8.5 to 9.7 ms | 16.9 to 17.2 ms |
| `bench_nested_step`, 20 round bodies in cylinders, cold | 0.59 ms | 0.90 ms |
| the same, warm | 0.42 ms | 0.76 ms |

Neither detection meets the city row on this VM. Detection is about 58% of the in-house step there and the
solver about 20%. The nested bar, at most 2 ms a warm step, is met. Ending the overlap search at 1e-6 m
instead of 1e-9 m took the kernel's nested step from 1.29 ms to 1.11 ms, and 1e-9 m is kept.

A wide flat box, in µs, against PHYS-09b's table. Warm and cold differ by under 8%:

| On half-metre cells | 2 m | 5 m | 10 m | 15 m |
|---|---|---|---|---|
| level height field | 36 | 171 | 628 | 1,399 |
| rough height field | 33 | 168 | 726 | 2,253 |
| level mesh | 39 | 176 | 636 | 1,445 |
| rough mesh | 37 | 180 | 771 | 2,332 |
| flush boxes | 89 | 471 | 1,815 | 4,009 |

Level ground grows as the area does. Rough ground grows faster, 2.9 to 3.1 times for 2.25 times the area: it has
nearly a normal for each triangle, and the contacts are sorted by normal. Accepted as an amendment of ruling 4;
the rest is PHYS-09d's.

**The suites on in-house detection.** 22 test programs of this crate and all of `euc_vehicles` were run on both. On
the backend's all pass. On the in-house, all pass but five tests, which expect the backend's own numbers:
- `no_grid_world_is_unchanged` holds the backend's exact hashes.
- `seam_crossing_at_200_kmh` is 1.03e-4 m off at 256 m regions against a bar of 1e-4 m.
- `a_fast_box_passes_over_every_seam` first shows the harm PHYS-57 mends on each of five roads, and in-house
  detection does not do it on two. With PHYS-57 none is caught on any road, on either detection. Caught without it:

  | Road | Backend | In-house |
  |---|---|---|
  | boxes | 1,888 | 2,120 |
  | hulls | 2,120 | 2,120 |
  | meshes | 1,083 | 2,120 |
  | batches | 1,881 | 0 |
  | fields | 1,591 | 0 |
- `nothing_goes_deeper_into_ground_in_small_cells_than_it_did` asks that PHYS-57 moves something at every speed.
  Nothing goes deeper.
- `pieces_fly_over_a_region_edge` has a thin stack of four, each of two bricks, asleep by 300 ticks. On in-house
  detection that one still rocks after 2,400. It is the solver's: of 200 such stacks 91 are awake after 2,400 ticks
  on the backend's detection and 96 on the in-house, and with one box a body all sleep on both.

PHYS-11, which turns the switch, settles each.

**Limits.**
- 9 of 117,709 random overlaps of a body with a closed mesh have no push: the body's middle is outside, and
  the one triangle it is in front of is clear of the body. All are over 0.2 m deep. Accepted as an amendment of
  ruling 4, whose "always" is now all but 1 in 10,000. PHYS-69 leaves that as the bound.
- One-sided by the content's own choice is not built: it needs a field in the cooked format, and no content
  asks for it.
- A mesh ring round a post keeps PHYS-09b's limit, and seams between colliders are PHYS-09d's.

**Tests.** `src/detect/tests.rs`: impulses over a rim at 1e-3 rad, equal boxes under 1e-8 m of jitter, no second
look at a pair at rest, sharing, a refused hull. `src/narrow/tests/warm.rs`: warm against cold over 48,000
contacts (3.6e-7 m at most) and nested round pairs, a rocking plate, two-sided sheets. `tests/detection.rs`:
full restores bit for bit into the same and other worlds with and without a grid, a heap of every shape,
sheets from both sides, refusals, two worlds restoring each other on two threads. `tests/detection_alloc.rs`: a
warm step allocates no more than on the backend.

**Reviewed.** Algorithm review, golden hashes and the points left open: `reviews/phys09c-ruling.md` (Decision Maker,
2026-12-25), approved with five changes, all made.

**Spec.** Task slicing step 11.

### PHYS-09d Seams between separate colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-09c | done |

**Scope.** Filed by `reviews/exact-sweeps-midphase-ruling.md`, B, ruling 2. PHYS-09b smooths the inner edges
of one shape, and knows nothing of the collider beside it: flush boxes, two meshes side by side and terrain
tiles that meet at a ridge can still trip a body. The step's detection sees every collider a body is near, so
it weighs their contacts together as PHYS-09b weighs one shape's parts. It covers static colliders in one
batch, in two, and on either side of a region's edge. Real steps, walls and lips stay.

**From PHYS-09c** (`reviews/phys09c-ruling.md`, 6). Limit the search for a contact that others clear by place as well
as by normal, so that a wide body on rough ground costs as its area does. Measure with PHYS-09c's table of wide boxes.

**Gate.** `a_floor_in_pieces_is_as_smooth_as_a_slab` with the pieces as separate colliders, across batches
and across region edges, and two terrain tiles that meet at a ridge. `a_step_is_felt_by_its_riser` and
`a_wall_and_a_lip_of_a_compound_are_felt` with separate colliders. Before PHYS-11's vehicle suite.
And, from PHYS-57 (`reviews/seams-handling-ruling.md`, A2), what a fast box closer than 2 cm still catches on:
`a_fast_box_passes_over_every_seam` (`tests/unreached.rs`) at 0, 0.5, 1 and 1.9 cm above the road and
sliding on its belly, on all five kinds of road, tilted 0 to 20 degrees, at 20 to 80 m/s: 0 of 60 starts caught.
And, from VEH-12 (`reviews/veh12-ruling.md`), a car that slides on one corner of its chassis over a height field:
the ignored `a_lost_front_wheel_does_not_stop_a_car_dead` (`euc_vehicles`, `tests/damage.rs`) runs and passes with the in-house detection on.

**Built.** On in-house detection only, so behind the same switch; the backend's detection is untouched.

- `src/narrow/beside.rs` weighs one contact of one piece of ground against the other pieces near the body: it keeps
  it, drops it when another piece's contact clears the body of all it touches, or turns it to where the ground does
  hold the body. The rule is PHYS-09b's: a push that goes along or into ground that meets it is a seam's.
- A contact over 2 mm deep in a mesh or a field is never just dropped. It takes the least push that clears what it touched, or
  what that one goes for in its turn, so a body that is in the ground is always pushed out.
- A push within 0.02 rad of straight out of its own flat is set upright and keeps all its points, and none is dropped for
  one that pushes nearly the same way. A body on pieces a little higher and lower than each other leans, and those
  contacts are its feet. The same holds among the parts of one compound.
- The rim of a mesh or a height field: a contact there is taken again from its triangle alone, and one deeper than
  2 mm by the least push over the rim, between straight out of the one tile and of the other.
- `src/detect/beside.rs`: before a step, the static colliders near each awake body are listed from the broad phase of
  the last tick; a body with fewer than two is left alone. The solver's contacts are weighed as the backend hands
  them over. Points that the solver is not given are marked in their manifold: impacts of the tick leave them out, and
  the next look at the pair forgets their impulses. Snapshots have the marks, and nothing else is kept from tick to tick.
- Ground whose contacts with the body a joint turns off is left out, and so is ground that moved since the last step.
- In `src/narrow/midphase.rs`, for compounds: how far the ground beside moves with a push is asked for as distances, so a
  piece that stands up to 0.5 mm proud is flush. Before, a flush floor in one batch caught 22 of 6,000 fast boxes, and
  let up to 15 of 400 resting ones through. The leaning above changes what compounds give, and so the golden hash of
  `composite_bits.rs`: 10 of its 1,200 cases.

**Measured.** Release, on a cloud VM.

- Fast boxes at 0 (sliding, and clear), 0.5, 1 and 1.9 cm, 0 to 20 degrees, 20 to 80 m/s, 6,000 starts a road:

  | Road | Caught before | Now |
  |---|---|---|
  | boxes | 3,430 | 0 |
  | hulls | 3,393 | 0 |
  | meshes | 3,437 | 0 |
  | one batch | 22 | 0 |
  | two batches | 3,422 | 0 |
  | fields | 0 | 0 |

  On a region's edge, on boxes, batches and fields: 729 of 2,160 before, 0 now.
- VEH-12's car without a front wheel loses at most 0.15 m/s in a tick; 13.5 on the backend's detection.
- At rest: 200 boxes a row set down on 1 m pieces, of boxes, meshes, fields and one batch, with steps of 0 to 0.4 mm, in the
  open, by a wall and in a corner, 72 rows. All sleep within 10 s, none creeps, and none sinks lower than on the
  backend's detection by over 0.1 mm.
- `bench_city_step`: 17.3 to 17.8 ms a step against 16.2 without this (8.8 on the backend's detection).
- `bench_tiles_step`, the worst there is, 1,000 bodies that each lie over a border of terrain tiles: 54 ms against 19
  without this and 16 on one field, about 35 µs a body on a border. A body on no border costs the look around only.

**A deviation.** "Limit the search by place" (from PHYS-09c) was built, measured and taken out. A 10 m box on the
bench's rough field took 0.81 to 2.3 ms with and without it, and on another field it was slower, as more patches were
left. Instructions a step grow 2.78, 11.0 and 26.1 million for boxes 5, 10 and 15 m wide: 2.4 times for 2.25 times the
area. So the work already grows about as the area does.

**Limits.**
- On tiles tilted by up to 0.03 rad, whose rims do not quite meet, 9 of 80,000 poses are left up to 11 mm deep where each
  contact by itself would clear them (the review's count). For PHYS-11.
- On rough tiles 1 shape of 72,000, up to 15 mm deep, is left 1.9 mm deep. A contact under 2 mm deep may still be dropped.
- Terrain in four tiles against the same in one, 48,000 poses over a ridge, a valley, a slope and a saddle (16,000 each up to
  1, 5 and 20 mm deep): 4 differ. Three are 1 to 5 mm too far on a saddle. One is a hull that is pushed 95 mm out along one
  tile's face where 1 mm out of the other's would do. These are counts, not bounds: the review's
  48,000 gave 8, three of them pushed 0.11 to 0.33 m too far. PHYS-69 says what bounds them.
- Uneven pieces up to 0.4 mm apart, 75,000 poses: 2 are held up to a few tenths of a millimetre off.
- Of 90,000 poses on flat floors in pieces, 5 stand up to 0.7 mm lower than on a slab.
- Contacts with a static collider that was made or moved since the last tick, and those of a body that wakes within a
  tick, are not weighed until the next.
- Dynamic bodies are not ground here. Kinematic ones are since PHYS-69.
- On in-house detection `nothing_goes_deeper_into_a_wall_than_it_did` joins PHYS-09c's list of tests that differ: it asks
  that PHYS-57 moves something at every speed, and at 90 m/s nothing is left for it to move. Nothing goes deeper. PHYS-11's.

**Reviewed.** `reviews/phys09d-ruling.md` (Decision Maker, 2026-12-25), sent back with six changes, then with
one more, all made. Rows of resting boxes had up to 76 of 200 awake before the first; now none. The second was that boxes let
fall on rough terrain in tiles sank in: with heights of 25 cm either way 12 of 1,800 were over 3 cm deep for 10 ticks or
more, now none, as on one field. The hash is approved there too.

**Tests.** `src/narrow/tests/seams.rs`: floors in separate boxes, hulls, meshes and fields against a slab, fast bodies, a
step, a wall and a lip, terrain in tiles against one field, uneven pieces, and what is
left on rough tiles clears the ground. `tests/unreached.rs`: the fast boxes above, on six roads and on
a region's edge. `tests/beside.rs`: a box slides over the ridge of two tiles as over one field, to 4 mm, on a region's edge
too, and is stopped by a step, a wall and a lip; boxes at rest, above; boxes on rough tiles of fields and of meshes; impacts tell no more than was given; ground that a
body is tied to does not hold it. A debug build rests 40 boxes a row and lets 240 fall. `tests/detection.rs`: full snapshots with bodies that slide over borders.
`tests/detection_alloc.rs`: no more allocations on two floors than on one. `euc_vehicles` `tests/damage.rs`: VEH-12's.

**Spec.** Task slicing step 11.

### TGS solver, split (was PHYS-10)

The solver itself first and alone, as the contact kernel was (PHYS-09a), then the step round it.

**How the step stands without the backend's.** The backend's step finds the contacts and solves them in one call, and
no hook lets another solver in between. Its collision-only step never sweeps, sleeps or knows of joints. But its tree
(`BroadPhaseBvh::update`), its bodies and its colliders can each be used alone. So the in-house step takes the pairs from
that tree and keeps pairs, contacts, islands and sleep itself, and the backend's sets stay as what queries, snapshots and
the rest of the crate read. Its own body store and tree come later, if the numbers ask for them.

| WP | Milestone | Size | Depends on | Covers |
|---|---|---|---|---|
| PHYS-10a | P4 | L | PHYS-09a, PHYS-09b | Contacts solved, as a pure function on plain data |
| PHYS-10b | P4 | L | PHYS-09d, PHYS-10a | Pairs, islands, sleep and events: the whole step in-house, behind the switch |
| PHYS-10c | P4 | M | PHYS-10b | Every joint of the API, drives and breaking |
| PHYS-10d | P4 | L | PHYS-10c | Colours, SIMD and jobs |
| PHYS-10e | P4 | M | PHYS-10c | `step_subset` by islands, and warm starts in body-state snapshots |

### PHYS-10a Solver kernel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-09a, PHYS-09b | done |

**Goal.** One pure function that moves a set of bodies one tick under gravity and contacts, stably, so that stacks
stand and fall asleep, whatever has the bodies and finds the contacts.

**Read first.** [physics.md](../../modules/simulation/physics.md): "Solver", "Determinism", "Stability" under Testing,
and the anti-pattern on raising iteration counts. Box2D v3's soft step. `reviews/phys09c-ruling.md`, 8 and 9.

**Change.** New files: `src/solve.rs`, `src/solve/` and `tests/solve_alloc.rs`. `lib.rs` names the module and its probe. Nothing
in the step calls it.

**API.** All crate-private, with no parry or rapier type in it: `solve(&Settings, dt, &mut [Body], &mut [Manifold], &mut
Scratch)`. A `Body` has its centre of mass, rotation, velocities, inverse mass and inertia, damping and gravity scale. A
`Manifold` has two bodies (or a body and fixed ground, which may move), a normal, up to four points with their gaps, friction,
restitution, and the impulses of last tick in and of this one out. Contacts are solved in the order given.

**Steps.**
1. Each substep: velocities, warm start, one pass with soft bias, positions, two passes without bias. Then restitution
   once, from the speed at which the bodies met.
2. Gaps are worked out again each substep from how far the bodies have moved, not found again.
3. A gap that is open lets the bodies close it within the substep and no more, so a contact found ahead is no wall.
4. Friction in two directions that do not depend on how the body slides, so that impulses last from tick to tick, held to
   the cone and not to a square. Plus friction against spinning about the normal, from the patch's own size.
5. Contacts with fixed ground go last in each pass.
6. Rotation by a body's own inertia, with the gyroscopic term solved so that it never adds energy.

**Tests.** In `src/solve/tests/`, with a small world of the kernel's contacts and no other part of the crate:
- stacks: 20 boxes drift under 1 cm sideways in 10 s and sink by under 2 cm, straight or each up to 2 mm off, those for 30 s
  too; a pyramid of 91 stands; three boxes stand with the top one pressed at 100 times its weight;
- of 200 stacks of four bodies of two bricks each, all come to rest (rapier's solver leaves about half rocking);
- PHYS-09d's boxes at rest, in the open, by a wall and in a corner;
- a box 100 times as heavy on a light one, sunk by under 1 cm;
- a box on a slope holds below the friction angle and slides above it, at the acceleration theory gives, whichever way
  the slope faces;
- restitution 0, 0.5 and 1 from 5 m, to 2% of the height; a stack that does not bounce by itself;
- momentum and angular momentum (to 1%) kept between free bodies, and energy never gained, over 32 random heaps and by
  sticks that hit the floor spinning;
- a spinning top and a long body turning about its middle axis: energy kept to 1% in 10 s, and never gained up to
  10,000 rad/s;
- bodies held to a plane rub as others do;
- balls, cylinders on their side and capsules roll 5 s at their speed and on their line to 0.1% and sink under 0.1 mm, up to 1,500 rad/s;
  balls that land spinning leave rolling at 2/7 of their rim's speed to 0.1%; balls thrown spinning gain nothing;
- bits: the same twice, and a golden hash; nothing allocated once the scratch is made.

**As built.** What differs from the plan, and why:
- *Six substeps with two passes each, not four with one.* With one, what is left of the push out of overlaps rocks brick stacks and
  bends a tower. Four substeps with four passes held one straight tower, but 13 of 60 with their boxes up to 2 mm off were
  still moving after 10 s. Six with two take the same time, and none of 24 is; the worst leans 3.4 mm.
- *Contacts that hold.* A soft contact is a spring, and 20 boxes on springs buckle: theory and the test agree. `sag` keeps 3% of
  what such a spring gives under a lasting load. The tower then sinks 13 mm by its own weight, 106 mm on the backend's solver, and the
  heavy box 7 mm, 35 mm on the backend's. The three numbers, `stiffness`, `damping` and `sag`, were found by trial, and the review
  moved each on its own. The ground needs no stiffness of its own.
- *A knock is not warm-started.* The push that stopped a hit used to begin the next substep, and threw bodies back and heaps
  up to 0.5% over their energy. What forces and lasting contacts bring as a substep begins is no part of a knock, or a hard press
  would never be warm-started and its stack would fall.
- *Inertia turns with the body*, and the rows with it, once it has turned 0.02 radians. With the inertia of the tick's beginning a third of
  the sticks spinning at 100 rad/s gained energy as they hit.
- *Round bodies say how round they are.* A ball's contact stays under its centre as it turns, where a corner goes round with its
  body. `Point::round` is the radius for a ball, a capsule and a cylinder on its side, and 0 for the rest (PHYS-10b gave it an axis too). Without it a ball
  at 10 m/s slowed to 2 in 5 s. A cylinder with one end pressed in
  deeper lies tilted, so part of its spin is about the normal. Its twist is held about what of the normal is square to its
  line of contact, or that part would be taken away and it would steer.
- *A free body's energy is set right after each substep*, as Newton's steps do not find the way of one that turns by radians
  at once.
- *A hard knock goes over its patch's points again*, four times at most, or a box that met a wall head on at 30 m/s left it
  sideways at 1 m/s.
- *The caller carries every impulse on.* When a patch loses a point, its push has to go to the points near it: dropped, the
  tower leans 54 mm and the heavy box sinks past its 1 cm. The tests' `World::touch` does it and PHYS-10b must.
- *A knock has its own speed*, `knock_speed` 0.6 m/s, apart from `bounce_speed`. At any number from 0.2 to 1, up to one heap in
  a hundred gains 0.1 to 0.3% of its energy in one tick.
- *An impulse too small to invert is none*, since PHYS-10b. What a wall pushes a slow ball with dies away to 6e-40 N s, and its inverse, infinite, stopped the step.
- *The golden hash* changed once, from `ccf99290` to `711f4e69`, for the review's changes 1 to 5.
- *No Miri.* There is no `unsafe` in it.

At 30 ticks a second a tower needs more than six substeps, and at 128 three do (`reviews/phys10a-ruling.md`).

**Cost.** 2,520 boxes in pyramids with 4,725 patches, all awake: 12.4 ms a tick on one core of a 2.3 GHz cloud Xeon, where the
backend's whole step takes 3.6 to 5.8 ms on the same scene. That is scalar code and more passes. PHYS-10d has to win it back.

**Settings.** None yet. `physics.substeps` is the caller's.

**Done when.** The tests pass with six substeps, and the cost of 2,500 bodies and their contacts is reported against
the backend's solver, about 20% of its city step.

**Review.** A solver, so a person's or the Decision Maker's review. That no test passes by a tuned number.
`reviews/phys10a-ruling.md`.

**Spec.** Task slicing step 12.

### PHYS-10b The in-house step: pairs, islands, sleep and events

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-09d, PHYS-10a | done |

**Scope.** `PhysicsWorld::advance` on PHYS-10a, behind an internal switch as PHYS-09c's is, with that switch on. Pairs from the backend's
tree and kept in handle order, contacts from the kernel, each lost point's impulse shared among those near it (PHYS-10a), islands by union-find each tick in the order of their lowest handle, sleep a
whole island at a time with the time and speeds the backend has. Events, impacts, full snapshots (bit for bit), sensors,
held and kinematic bodies, wakes, regions and seam groups as now. PHYS-57's rule stays: a gap is measured to an endless plane, and only that rule knows where the shape ends. A `Ccd::Swept` body
is stepped as the others until PHYS-11, with the contacts found ahead of it and no sweep. A world
with joints is refused until PHYS-10c.
From PHYS-10a's review (`reviews/phys10a-ruling.md`, "For PHYS-10b"): impulses, `drag` and `twist` scaled when a substep's length
changes; six substeps at 60 Hz and three at 128 in this step, with `physics.substeps` the backend's until PHYS-11; velocity
along a locked axis set to 0; `Point::round` filled in from the shapes, as the tests' `Form::round` does; explicit masses over
1e30 kg refused, and no velocity that is not finite handed to the kernel; the old `total` cleared on patches that are not solved. If pairs, islands and sleep do not run by the
middle of it, events, snapshots and regions are split off.

**Gates.** The crate's suites on both steps, with each test that differs named and why, those for swept bodies too. PHYS-09d's `boxes_come_to_rest_*`.
PHYS-10a's askew towers, press, spinning hits and heavy box through the world, asleep at 10 s and still at 30.
Stacks of four bodies of two bricks each fall asleep, as those of `pieces_fly_over_a_region_edge` do.
`bench_city_step` and `bench_nested_step` on both, on one machine, with detection's share, and how much of the PHYS-09c step was the backend
building its solver graph again. The time and size of a full snapshot.

**Change.** New: `src/world/step.rs`, `src/solve/rest.rs`, `tests/step.rs`. The switch is `PhysicsWorldDesc::in_house_step`, hidden, off, and without
meaning unless `in_house_detection` is on. `EUC_PHYSICS_STEP=in-house` turns both on for the tests of this crate and `euc_vehicles`.

**As built.**
- *What a tick does*: what the game changed, found by comparing with what the last step left; pairs from the backend's tree; the ground beside the
  bodies; contacts; islands; solve; events; sleep. `Own` is what goes on to the next tick and is in full snapshots. The rest is scratch.
- *Round bodies carry their axis.* PHYS-10a took a cylinder as round on its side only. Tipped on its rim it sank up to 78 mm as it rolled. `Point::round`
  is now a radius and an axis for each body, so that a rim rolls as a side does, and the twist is about what is square to that axis however many points
  the patch has: on a mesh a cylinder has three or four in a line, and steered. Its golden hash did not change.
- *Impulses follow a point by its name, within 2 cm.* A mesh's feature of the same name far off took one, and with it threw a body.
  Which patch is which goes by normals in the world, not in the first body's frame, or a body that turned lost all of them.
- *What the game pushes into the ground is a force.* A game pushes by an impulse before each tick, as a car's wheels do. At once that is a knock, which
  no contact may expect again. A stack with 30 boxes' weight pushed on it each tick fell over, a 5 kg sheet under a
  car's wheels sank 40 mm into the road, and a car resting on three wheels and a corner rocked for good. So where what a body rests on holds it against the push and
  its weight, worked out for that body alone with all else standing still, the push works through the whole tick (`solve::spread`). A push
  that moves its body acts at once, as before. So does a blow, over twice the last tick's push, that drives a body against another that may move and
  bounces, for a force does not bounce: a struck ball would keep half of what it should pass on.
- *Impulses grow by 8 times at most* when a tick is longer than the last. Part of them pushes overlaps out, and after a tick of a microsecond a stack was thrown.
- *Masses over 1e30 kg are refused* by every world. A velocity that is not finite is set to 0 before the solver has it.
- *No sweeps, for any body.* PHYS-11a has them.

**Tests.** `tests/step.rs`: askew towers, stacks under loads and bricks sleep and stay; spinning bodies, tipping cylinders and landing
balls gain nothing; round bodies roll on slabs, tiles, meshes and each other, as the first of the pair and as the second; a sheet under a rolling load; a push that
moves a body is not put off; a struck ball passes the blow on, and a bouncy stack stands under a load; a ball that rolls slowly to a wall lies there; a tiny tick throws nothing; what wakes and what does not; platforms; events once each; full snapshots go on bit for bit, with and without regions, on 0
and 3 workers; ticks of uneven length; what is refused. Towers of twenty, askew and
exactly straight, are within 10 mm of where they stood at 10 s when kept awake, 5.5 at worst. They sway before that, and may fall asleep as they do: then up to 31 mm, for a bound of 40.
A disc on its edge, 0.1 m by 4 cm, steers 3.3 degrees in 5 s at 1,000 rad/s.

**The older suites on the new step.** All of both crates run on it. PHYS-69 settled two, both in `beside.rs`. PHYS-11a settled five more, one in `wheels.rs` and four in `unreached.rs`, by its sweeps and by asking only the backend's step that PHYS-57's rule changes something. These differ:

| Test | Why | Whose |
|---|---|---|
| `regions`: `no_grid_world_is_unchanged` | It has the backend's hashes | none |
| `detection`: `it_is_off_by_default` | The environment turned it on | none |
| `src`: `mpsn_v1_reads_as_region_zero`, `mpsn_v2_round_trips_region_ids`, `a_load_is_what_moves_the_body` | They are about the backend's snapshot versions and its joints' loads | none |



**Cost.** Release, one core of a cloud Xeon, medians. The city without its 50 ragdolls, 2,040 bodies awake and 900 asleep:

| | Backend | In-house detection | Whole step |
|---|---|---|---|
| City, ms a step | 6.2 | 14.6 | 17.9 |
| Nested round bodies, ms, cold and warm | 0.59, 0.42 | 0.86, 0.74 | 0.90, 0.80 |
| Full snapshot, ms | 2.2 | 1.7 | 1.0 |
| Full snapshot, MB | 12.4 | 10.1 | 7.5 |

Of the whole step contacts take 8.8 ms, the ground beside the bodies 0.8, pairs 0.7, islands 0.1 and the solver 7.5. All that the backend does in the PHYS-09c step besides
detection, its solver graph and its solver together, is about 5.3 ms. A warm step allocates a third as often as the backend's (720 times against 2,100 in 60 steps).
It is behind the switch, and PHYS-10d has to win it back.

**Known limits.** Kinematic bodies that stand still do not join islands.
A cylinder rolling over a mesh at 100 rad/s hops by up to 3.1 mm. One of 0.1 m dropped on its rim at 0.3 rad from lying while it spins at 100 rad/s lands on its other end up to 13 mm deep, nine in ten under 8 (52 and 14 before PHYS-69). One hard blow
on a stack makes its top jump: 6 cm at 10 m/s. A push off centre on a box that slides loses up to 6% of its friction. A blow under 1 m/s between
touching balls does not bounce. A light body between two heavy ones that move gives way a little: 4 mm under a parked car on a plank of 10 kg on a lift.

**Reviewed.** `reviews/phys10b-ruling.md` (Decision Maker, 2026-12-26): approved with five changes, all made. The two rows in `ci/code-pins/allow.ron` are approved there too.

**Spec.** Task slicing step 12; "Step pipeline".

### PHYS-10c Joints in the in-house solver

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-10b | done |

**Scope.** Rows for every `JointKind` there is, with limits, ragdoll drives, the breaking force and torque, contacts between joined
bodies off or on, and joints to the world. Impulses kept from tick to tick and in full snapshots. D6 is PHYS-11b's.

**Gates.** `tests/ragdoll.rs`, `tests/ragdoll_drive.rs`, the joint tests of `tests/physics.rs` and all of `euc_vehicles` on both
steps. A pile of 30 ragdolls asleep within 5 s. A chain of 20 with a load 100 times a link's mass stretches by under 1%.

**As built.**
- *The joints of an island are solved together, exactly* (`src/solve/ties.rs`), and not one after another as contacts are. Passes one
  joint at a time need as many as a chain has links, and with a load many times a link's mass the impulses that are kept
  from tick to tick swing up until the chain flies apart. So each pass takes the joints away from the ends in, each making the body it leaves as much harder to
  move as what hung on it does, and comes back. Its time grows with the number of joints. Joints to fixed bodies go at any time, and
  several between the same two bodies count as one.
- *Loops too.* The last joint of each loop is put aside. What each of its pushes does while the tree holds is worked out by a pass over the tree, and they are
  solved together by that. So for 48 pushes at the most in a call, 16 ball joints. Any more are solved one at a time and give a little.
- *A push that is nearly done by others already* goes part of the way in each pass, and not all of it at once: it is taken to have a ten-thousandth of its own ease besides what is
  left it. A frame of hinges in a plane holds itself more ways than it needs, and in a net stretched flat what is left of a push is rounding or next to
  nothing, so that solved outright it grew without end. Dropping such pushes made the frame give.
  A ten-thousandth is the most: from 1e-6 up to it the tests pass, and at twice as much the hinged frame moves at over a millimetre a second.
- *Limits* are one push each way. A joint's stops are solved with each other, five times over, as its own locks hold its two bodies and nothing else does; then its locks take up what that did,
  before the next joint's. That way no pass can add to the error. By what the whole tree holds, which is nearer to the truth, two limits that pull
  one body to and fro push without end. Before the stops the tree is solved once, for they count on the locks. Limits have friction, 0.5 of what presses them, or a limb that leans on
  two rocks for long: with 0.3 four heaps of ragdolls in 330 were awake after 9 s, and with 0.5 none.
  Angles are measured from the middle of the range, so a hinge's limits may be up to half a turn each way.
- *Joints that cannot all be kept*, as an editor or a teleport makes them, are pulled together at 3 m/s at the most and give as they are off, up to 0.002 of the bodies' ease at 0.1 m or rad. Where that
  is not enough and a body on a joint would pass both 400 m/s and what it had as the tick began, it keeps what it had and the joints of its island begin
  anew without their impulses. One that would only turn faster than 1,000 rad/s is slowed to that, and its joints go on (`Ties::calm`; PHYS-11c).
- *Drives* are springs worked out for the substep's end, so none is too stiff.
- *A light link that is pulled hard* turns back faster than a substep can follow. For the tick it has at least the inertia that it can follow (`Ties::brace`).
- *A load brakes the turning that its joint leaves free* (`joint_brake`, 0.015 s), except about its own line, and not at all on a joint with a drive about any of its turning ways (PHYS-68). Without it a hanging bridge of planks trembles under a car and creeps by 18 mm in
  5 s, for 10. What a body needs to go round the joint is no load, or a weight whirled at 10 m/s would have 5 after a second. It brakes no harder than at 0.25 rad/s (PHYS-74). In swings slower than that a weight on a metre loses 7% of
  its swing a second to it, one on ten metres 0.7% and one on 0.3 m 22%, and larger ones on a metre about a twentieth of a radian in 7 s.
- *The breaking force and torque* are the mean of the whole tick. A joint that sleeps does not break. The backend's step takes its last substep's for all of them
  (PHYS-63).
- Joints go before contacts in each pass, and islands with joints have four passes for two. A joint wakes both its bodies when it is made, removed or moved, and what
  it pushed goes along to another region and into full snapshots.
- *Tried and dropped*: giving contacts the mass of a limb with all that hangs on it. Heaps never slept.

**Tests.** `src/solve/tests/joints.rs`: a chain of 20 with 100 times a link's mass hangs straight, swings and folds; a beam of ten welded boxes stands out from a wall with five times a box's mass at its end; free bodies on every kind of joint,
without limits, keep their momentum and gain no energy; hinges stop at their limits; rails and ropes end; drives of any stiffness turn to their target; a bar leaning on
limits in 40 directions comes to rest; rings, a hinged frame, a swing and nets hold 100 times a link's mass. `tests/joints.rs`: every kind, on both steps; breaking at the force and torque given, to 5%, and not asleep; a weight on an arm of up to 10 m stops at its
limits; the brake; contacts between joined bodies on and off; waking and sleeping together; a lift; a chain; a heap of ragdolls; full snapshots bit for bit. `tests/joints_random.rs`, in release, and fewer of each in debug:

| At random | Worst |
|---|---|
| 3,000 pairs of boxes on a joint with limits, thrown at up to 40 m/s and rad/s | None gains energy |
| 2,000 pairs with two or three joints that do not fit each other | 88 m/s |
| 360 flat nets of 3 to 5 knots a side, with up to 100 knots' mass | 0.13 mm apart |
| 200 worlds of up to 28 bodies and their joints, changed as they go, a third on regions | 465 m/s; all end, finite, and go on bit for bit from a snapshot |
| A ragdoll hit from 16 sides by 1,500 kg at 100, 300 and 400 m/s, 50 kg at 400 and 10 kg at 900 | No limb passes 1.3 times the speed of what hit it |

| Held | Apart at the most |
|---|---|
| Chain of 20, 4 m, with 100 links' mass: hanging, let go level, folded over itself | 0, 0.03 and 0.3 mm |
| Beam of ten welded boxes with 20 times a box's mass at its end, 10 s | 0 mm |
| Welded ring of 12 with 100 links' mass | 0.007 mm |
| Hinged frame of five bars with 100 times a bar's mass | 0.001 mm |
| Net of 7 by 7, 36 loops, with 100 knots' mass in its middle | 22 mm in 3 m |

**The heap of 30 ragdolls**, 330 ways of dropping it: half are asleep in 4.8 s, nine in ten in 6.0, all in 8.8. On the backend it is 7.9 s for half and 6 of 32
never sleep. The review restated the gate: half within 5 s, nine in ten within 7 and all within 12. The test tries 24 in release, with 5.5 s for half.

**The older suites on the new step.** The table of PHYS-10b has what is left. All of `ragdoll`, `physics` and `determinism` pass, and all of `euc_vehicles` but its four rows.

**Cost.** Release, one core of a cloud Xeon, medians. The city with its 50 ragdolls, 2,490 bodies awake: 27.5 to 28.3 ms a step, 17.1 with in-house detection only and 8.2 to 9.3 on the
backend. The ragdolls are 9.7 of it, 0.19 ms each with their contacts, where the backend takes 2.1. A full snapshot takes 1.1 ms for 2.4. The solver allocates nothing for joints once its scratch is made
(`tests/solve_alloc.rs`). PHYS-10d has to win the time back.

**Known limits.** A net with over 16 loops gives by millimetres under a heavy load, and may open for a moment by more. Every loop costs a pass over all the joints for each of its pushes, each substep, and those left over a pass over all
bodies each: PHYS-10d's to make cheaper. What rests on a limb does not know what the limb hangs on. A car that stands on the bridge of planks creeps by up to 3 mm in 5 s at 15 places of 16, and 15 mm at one; on the backend 2 to 8 at each.
A chain whose links have a hundred-thousandth of its load comes apart. A ball joint put a hundred radians out of its limits turns for ever.
Limits give along a chain under a load: ten links with ten times a link's mass at the end, limited to 0.1 rad each, bend by up to 0.5 (on the backend 1.96).
A weld bears so much and no more: ten welded boxes of 20 cm bear 20 times a box's mass at their end and come down at 50, and twenty bear 10 and come down at 20.
Nothing speeds a body up past 400 m/s, gravity and engines among them, on either step (PHYS-11c). While that guard works, the joints of the
whole island begin anew in each substep, and its limits hold several times worse. `reviews/phys74-ruling.md` judged the brake and the friction of limits.

**Reviewed.** `reviews/phys10c-ruling.md` (Decision Maker, 2026-12-26): seven changes asked for, all made; approved at the second look with five more, to documents, a comment
and tests, all made.

**Spec.** Task slicing step 12; "Solver", joints.

### PHYS-10d Solver speed: colours, SIMD and jobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-10c | done |

**Scope.** Contacts and joints coloured so that no two of a colour share a body, solved 8 or 4 wide in a new crate
`euc_physics_simd` (`unsafe` allowed there only), islands as jobs, and those over 1,024 bodies by colour. Detection by pairs as jobs too.

**Gates.** The scalar and SIMD paths bit-identical in deterministic mode, and the same bits on 0, 1, 2 and 4 workers. Miri on the
scalar path. `bench_city_step` no slower than the backend's on one machine, which PHYS-11 needs before the default changes. PHYS-10a's
`bench_solve` too, from 12.4 ms against the backend's 3.6 to 5.8.

**As built.**
- *Four lanes without `unsafe`* (`src/solve/wide.rs`). Lanes are plain arrays of four `f32`, as cloth's are of eight (`src/cloth/solve.rs`), which the compiler turns into
  vector instructions of whatever it builds for. No instruction set is named, so there is no second path to hold to the first, no crate `euc_physics_simd` and nothing for Miri.
  Rust fuses no products of its own accord, so the bits are the same whatever the width of the machine.
- *Contacts* are coloured within their island and solved four manifolds at a time (`src/solve/blocks.rs`). Those with a fixed body have colours of their own and come last, so the ground has
  the last word. What finds no free colour of 63, as a hundred things on one tray do, is solved one by one. No lane looks at another and a colour goes by what is in the
  island alone, so an island comes out the same whichever others are solved with it, and islands without joints can be solved many at a time.
- *Joints* are not coloured. An island's are solved together, from the ends of its tree in and back (PHYS-10c), and one waits for the next. Each push works on both bodies in vectors
  (`src/solve/push.rs`), and a joint none of whose limits is near skips them.
- *Bodies turn* four at a time (`src/solve/spin.rs`).
- *Jobs.* Pairs find their contacts in jobs of 64, then one pass in order gives the events and wakes. Islands are solved in shares of about 128 bodies, one with joints alone, and stored one after another. Each job borrows its working memory
  and gives it back (`src/pool.rs`).
- *A pair that has hardly moved keeps its contacts*: by under 0.1 mm and a thousandth of a radian since they were found, not since the last tick, so it cannot creep. The gaps follow what it did move.
- *Bodies with one piece of ground under them* are left out when what lies beside a contact is looked for (PHYS-09d).
- *The golden hash* went from `711f4e69` to `6061d668`: contacts are solved in another order.

**Not built.** An island of over 1,024 bodies over many cores: PHYS-65, in review.

**Tests.** `src/solve/tests/blocks.rs`: eleven heaps of every form come out bit for bit the same solved together, in two halves and each alone; a tray with a hundred boxes, more than there are colours, lies still.
`tests/joints.rs`, `any_number_of_workers_gives_the_same_bits` and `..._on_tiles`: heaps, ragdolls and a lift on 0, 1, 2 and 4 workers, on one slab and over the borders of rough tiles, where events are compared too, with regions and without.
`tests/step.rs`: a box that creeps off a table by 0.05 mm a tick tips (`what_creeps_is_looked_for_anew`), so kept contacts do not creep with it. How deep a steep fast cylinder lands and how far one hops on a mesh are chance, so 40 of each are tried
(`few_steep_fast_cylinders_land_deep`, `few_cylinders_hop_on_a_mesh`). They were the same before this package. `tests/solve_alloc.rs` and `tests/detection_alloc.rs` as before.

**Cost.** Release, a cloud Xeon at 2.3 GHz with four cores, medians, ms a step:

| `bench_city_step` | Backend, which uses one core | In-house, one core | Two | Three | Four |
|---|---|---|---|---|---|
| With 50 ragdolls, 2,490 awake | 8.6 | 17.9, from 29 | 10.4 | 7.9 | 6.8 |
| Without them, 2,040 awake | 6.1 | 10.6, from 19 | 6.6 | 5.2 | 4.5 |

So the city's gate is met from three cores up. `bench_solve` misses its gate in one call and meets it in shares, as the step has it.

| | Backend | Before | Now |
|---|---|---|---|
| `bench_solve`, 2,520 boxes in pyramids, one core | 3.6 to 5.8 | 12.4 | 7.4 in one call, 5.0 to 5.4 in 21 shares as the step has it |
| `bench_nested_step`, a warm step | 0.42 | | 0.78 |

One island, boxes in a pit, all awake: 1,000 take 2.8 ms on one core and 1.9 on four for the backend's 1.8, and 4,000 take 12.1 and 11.6 for 8.1 (taken while other programs ran). There four cores only help to find
the contacts: PHYS-65.

On one core the city's step is contacts found 6.0 ms, islands with joints 5.7, without 3.2, and the backend's tree 0.8.

**Reviewed.** `reviews/phys10d-ruling.md` (Decision Maker, 2026-12-26): approved with seven changes to tests, documents and comments, all made.

**Spec.** Task slicing step 12; "SIMD".

### PHYS-10e Subset steps by islands, and warm starts in snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-10c | done |

**Scope.** `step_subset` solves only the islands of the listed bodies, with statics and kinematic proxies. Warm-start state in an
optional `MPSN` section (format version 3, moved here from PHYS-09), and the cost of a changed state's mass properties in a restore (PHYS-17), so a body-state restore is bit-exact in contact whatever the
world's state at restore. A version 3 reader still reads versions 1 and 2.

From PHYS-10d's review: what a kept contact is depends on the pose it was found at, so the `MPSN` section carries that pose too, or a restored world and one that went on differ.

**Gates.** `tests/step_subset.rs` and `tests/snapshots.rs` on both steps. `bench_step_subset` meets `bench_resim_window`'s physics share.

**As built.** All of it is on the in-house step only, which is off by default. The backend's step is as it was, but for one fault named last.
- *A subset step is the step.* What is not listed is a wall that stands still (`Kind::Held` in `src/world/step.rs`): not moved, woken or written, and of no velocity to what
  meets it. No proxies are made and taken back. What would have woken a held body is noted (`Known::is_roused`) and wakes it in the next step it is in. So a pile in reach
  gets no `Wake` from being held, and one whose support is gone hangs until then, where the backend moves it though it is not listed.
- *Body-state snapshots carry what the step keeps* (`src/snapshot/kept.rs`): for each moving body how the last step left it; its pairs, with the pose each was found at, their patches
  and their impulses; and what its joints hold, a joint to the world too. A restore forgets what the restored bodies have touched since, puts these in its place and leaves out what is gone. A pair
  that the tree has yet to find is kept only if the next step's search finds it. `MPSN` version 3 has it as a section after the joints, about 0.6 kB for each body in a heap. Versions 1
  and 2 are read, and are what other worlds write, byte for byte as before.
- *Regions.* The section names bodies, colliders and joints by the engine's handles, and a static batch's parts by their region's (`src/world/seams/kept.rs`). A restore makes again the copies that contacts
  need, puts the others where their bodies are, and sets what the world has told of as touching, so that contacts begin and end once each in what comes after.
- *A body that goes to another region takes its contacts along* by the same way: its pairs with what is in the new region too, a batch's parts among them.
- *What is exact.* After a restore the ticks come again bit for bit, whatever the world's state was, if the bodies left out do what they did. With regions one more thing is needed: that no body has gone to another region
  since the snapshot. One that has gets new handles in the backend, and those set which of a pair is first and the order that contacts are solved in. What rests is
  then within 0.01 mm. What falls on something may bounce another way: up to 65 mm off in 12 ticks in the test's heap. And a world that has never stepped, as one that a repro bundle is read into, wakes
  what sleeps when it takes a snapshot, for 1.2 mm in 20 ticks. After one step of its own it is exact.
- *Impacts are not in it.* Which pairs have told of an `Impact` already is not in a body-state snapshot, on either step, so replays that are bit for bit alike tell of more of them: 119 to 131 where the first run told 113.
- *What a restore does not find.* A contact with what is gone wakes what lay on it. One that the next step's search does not find ends with its `ContactEnd` and wakes both. A joint made since the snapshot holds nothing at first.
- *The backend's list of changed bodies* is emptied when a body is new.
- *A fault of both steps, found here.* On a grid with a kinematic body, a dynamic body at some 1e10 m/s kept the step from ending: it looked for regions at every place that the body could reach.
  It looks among the regions there are.

**Cost.** Release, cloud VM, medians. `bench_step_subset` 0.85 ms, for the backend's 5.2: over the 0.8 ms of `bench_resim_window`'s physics share and under its limit, 1.5.
`bench_step_subset_quiet` 0.58, for 0.54. `bench_snapshot_restore`, 2,000 bodies that touch nothing, 0.31 ms for the backend's 0.22, both over the row's 0.1 and limit of 0.2 on this VM:
what the step keeps costs 35 µs to take and 35 to put back. The rest is as in PHYS-17. Bodies in contact cost more. 2,000 boxes in stacks of five:

| | Take, ms | Restore, ms | Bytes |
|---|---|---|---|
| Backend | 0.03 | 0.21 | 190,000 |
| In-house | 0.4 | 0.7 | 1,310,000 |
| Backend, one region | 0.13 | 0.48 | 206,000 |
| In-house, one region | 0.6 | 2.4 | 1,326,000 |
| In-house, on a corner | 0.75 | 4.1 | 1,326,000 |

A restore of 20 bodies among 20,000 loose statics takes 0.12 ms on a grid (`bench_restore_among_statics`). **Not done:** the mass properties that the backend works out for every body it is told to
move cannot be left out from outside it. They stay as they are: bodies of the engine's own were found not worth building (PHYS-82c, closed).

**Tests.** `tests/replay.rs`: a heap of 40 boxes, balls, capsules and dumb-bells with chains of joints, on a floor and a lift, goes back bit for bit from five moments, from memory and from bytes, at once and
after a second more, with the contacts that begin and end, in one world and in a region; on the corner of four regions within 0.1 mm once it has settled; what is gone is left out, and what slept on it falls; a contact that is
not there any more ends; a joint made since starts afresh; damaged bytes never panic. `tests/step_subset.rs`: what is held stands still,
and wakes in the next step, with regions too. `tests/seams.rs`: a step ends at any speed. Two bounds there are wider on the in-house step. In 2,048 m regions the slide at 200 km/h may be one step of an
`f32` further off than in a world without regions (0.21 mm for 0.16; the limit of 0.4 stands). The ball that comes down against a pile may be 5 mm off, for 2: with no regions at all a start 0.05 mm aside ends 6 mm aside.
So it is thrown from 40 more starts: half within 1.2 mm, the most 4.2, for bounds of 2 and 10.
In 256 m regions the slide is 0.02 mm off after 100 ticks, for a bound of 0.1, where it was 0.4. `tests/snapshots.rs` and `tests/step_subset.rs` pass on both steps. In
`a_restore_then_subset_uses_current_poses` the ball starts 3 cm over the pile, not 2 mm, which is touching here.

**Reviewed.** `reviews/phys10e-ruling.md` (Decision Maker, 2026-12-26): approved with nine changes, all made.

**Spec.** Task slicing step 12; "Networking".

### Swept CCD, D6 joints and the switch, split (was PHYS-11)

Three things that do not wait for each other. Where a document names PHYS-11 for a test that differs, it means PHYS-71, or whose PHYS-10b's
table says; for overlaps and tiles PHYS-69; for the default backend and its numbers PHYS-74.

| WP | Milestone | Size | Depends on | Covers |
|---|---|---|---|---|
| PHYS-11a | P4 | M | PHYS-09d, PHYS-10d, PHYS-10e | Sweeps in the in-house step |
| PHYS-11b | P4 | M | PHYS-10d, PHYS-10e | D6 joints, and hulls from bare points without the backend |
| PHYS-11c | P4 | M | PHYS-68, PHYS-69, PHYS-70, PHYS-71, PHYS-73 | A game may choose the in-house step |
| PHYS-68 | P4 | M | PHYS-11a, PHYS-11b | Bounces, chains and joints that gain no energy, and loads that brake no motor |
| PHYS-69 | P4 | M | PHYS-68 | Bodies at rest and in motion on tiles, meshes and moving ground |
| PHYS-70 | P4 | S | PHYS-11a | What sweeps left: allocations, one deeper tick, height fields from below |
| PHYS-71 | P4 | M | PHYS-68 | Vehicles on the in-house step, and the tests that differ |

PHYS-68 to 71 were split off PHYS-11c on 2026-12-26, so that each fault is mended and judged by itself. PHYS-11c was split again the same day (`reviews/phys11c-route-ruling.md`):
it makes the in-house step a choice, PHYS-72 makes it cheap enough on one core, and PHYS-74 makes it the default.

### PHYS-11a Swept CCD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-09d, PHYS-10d, PHYS-10e | done |

**Scope.** Sweeps in the in-house step against what stands still for every fast body, as the backend has (PHYS-10b), and against what moves for `Ccd::Swept`.
PHYS-57's gate (`tests/unreached.rs`, and `a_fast_chassis_passes_over_every_seam` of `euc_vehicles`) runs on it, and so does its harness of bodies turned aside within a tick (`thrown_about`).

**As built.** `src/world/step/sweep.rs`, on the in-house step only, which is off by default. The backend's step is as it was.
- *Who.* After the solver has moved the bodies, each that went over half of its least thickness is swept from where it was, against what is static or kinematic. The backend leaves out the kinematic. A body with `Ccd::Swept`
  over `physics.ccd_swept_speed_mps` is swept against moving bodies too, but not against others like it, once all others have ended the tick.
- *Only what is really in is put back.* The backend stops a body at the first touch. Here that took from bodies what the contacts had already handled: a rolling cylinder hopped and lost speed on tiles, and a
  spinning box gained energy. So a piece is put back only if it ends more than 5 mm, or a fifth of its least half-thickness, behind the face it met. A face that it was before and is still before it did not go through,
  so what slides is not held up by the edges inside flat ground. Each triangle of a mesh, cell of a field and part of a compound is judged by itself.
- *No energy from it.* A body put back to before it fell has not the speed of that fall, and one put back in its turn has its spin turned with it.
- *What touches from the start.* The contacts are to push it out, and one at the end of a long box turns the box while its middle goes on through a thin wall. So the way of each piece's centre is a ray, and
  if that meets the wall the centre is put back along it to just before the wall. That also catches what a round shape's sweep misses.
- *What moves* is where it ends the tick, and the body comes at it from where it was as seen from there. For a loose body its turn is left out.
- *Sensors* that a body passes through whole within a tick are entered and left. One behind the wall that stopped it is not.
- A body whose colliders are meshes or height fields is not swept, as on the backend.

**Numbers.** 61,440 bodies of eight kinds, the smallest of 4 mm, thrown at a sheet of 1 cm, a mesh or a field at 40, 90 and 250 m/s: 3 end behind it, all of them astride of it for a while. In `thrown_about`, bodies are thrown again and again at the thin walls of a room, half of the time while
they are in one: of 302,400 body-ticks none ends behind a wall, for the backend's 210. One goes over 1 cm deeper for PHYS-57's rule, 2 cm, where the backend has 11, up to 41 cm; `reviews/seams-handling-ruling.md`, A1, allows none at the switch, so it
is PHYS-70's. Frictionless boxes and discs slide 150 m at up to 60 m/s over flat meshes, fields, tiles and batches within 2 m of what their speed says; on tiles under 20 times their weight, 145 m. Between two sheets at 15 to 90 degrees fewer bodies end outside than on the backend in every case tried, but not
none: in a wedge of 15 degrees at 60 m/s 87 to 145 of 57,600 body-ticks, for 162 to 240. A wall that comes at 5 m/s lets nothing through; at 20 m/s and more many get behind it, on both steps, fewer here. A body smaller than the wall's way in a tick can too.

A city block takes 18.6 ms on one core and 7.3 on four, 1 to 7% of it for sweeps, on a cloud VM. 1,024 boxes at 90 m/s over a field, all swept in every tick, take 0.88 ms a step for the backend's 0.45.
A warm step allocates nothing for bodies that are not swept. Over 240 steps of 40 bodies at 90 m/s that hit a wall it does:

| | Ball | Box | Cylinder | Hull |
|---|---|---|---|---|
| In-house | 2,540 | 7,160 | 69,960 | 6,920 |
| Without sweeps | 1,520 | 2,920 | 2,140 | 2,640 |
| Backend | 3,240 | 6,762 | 76,573 | 53,095 |

**Tests.** `tests/sweep.rs`: thin sheets of every kind; how far things slide on flat ground in pieces; a wall that comes at what is thrown at it; a loose sheet and a swept ball; what does not meet does not stop a body; sensors; the same bits on 0 and 3 workers and after a restore; a subset's step; a sheet on a region's edge.
`bench_fast_boxes`. `step.rs` keeps the sweeps honest: round bodies still roll, and spinning and tipping ones gain nothing. All of `tests/unreached.rs` passes on both steps; three of its tests also ask that PHYS-57's rule changes something, and only on the backend's step now, as the kernel leaves
it nothing to do in one batch, on fields and at 5 m/s. `a_car_at_80_mps_does_not_pass_through_a_pole` has a wider bound on the in-house step: a pole at the car's very corner leaves it 11 of its 80 m/s, thrown well aside, for a bound of 15 where the backend's is 5.
In `seams.rs` `bodies_that_overlap_are_in_one_region` asks for 20 pairs met and not 100: 117 on the backend, 55 in-house, with sweeps or without.

**Reviewed.** `reviews/phys11a-ruling.md` (Decision Maker, 2026-12-26): approved with seven changes, all made.

**Spec.** Task slicing step 13.

### PHYS-11b D6 joints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-10d, PHYS-10e | done |

**Scope.** D6 joints for ragdolls, props and off-road vehicles, on the in-house step. Name what builds hulls from bare points once the backend goes (PHYS-09c).

**As built.** Provisional on: PHYS-10d and PHYS-10e (both `review`). `JointKind::D6(D6Desc)`: each way along and about the axes of `frame_a` is `Locked`, `Limited` or `Free`, on both steps. Shut and limited as a weld, hinge, slider, ball or limb is, it is that joint to the bit.
- *Drive.* `JointDrive` has a spring, a damper and a greatest push for each way, a pose where the springs rest and a speed for the dampers; without stiffness one is a motor. `PhysicsWorld::set_joint_drive` changes it as a
  game goes, wakes the bodies if it is another, and takes ball joints too. In a world of entities the `Joint`'s own drive does the same and the joint is not made anew. Ragdoll drives are built on it, with the same bits.
- *A greatest push* is not a clamp after the solve, which would open the joints around it. A spring that asks for more is spent: it pushes its most, and the joints are solved again without it, up to four times a pass.
- *Ends that give*, on the in-house step only. The backend has no place for them and holds them hard. Their stiffness is for the bodies' masses and mean inertias alone. By what the joint's locks and springs leave free it changed as
  the bodies turned or a motor came to its most, and threw back up to 1,000 times the energy that came.
- *Joints that cannot be kept* no longer reach what their bodies touch: a body that a joint flung was calmed only after the contacts had passed it on, and one of 200 random worlds had a body at 186 km/s.
- `MPSN` version 3 keeps three numbers more for each joint. It changed before any release.

- *A swivel*, one way that turns freely beside others that are limited or shut, has those measured by where its axis points, so that it turns round and round. The backend's step measures them by parts of the turn, and jams where one is limited and the other shut.

**Limits.**
- The other angles are the backend's, twice the arc tangent of a part of the turn over its `w`. Where two ways turn freely beside one that does not, that one means nothing near half a turn. A wheel that steers and spins is two joints.
- *Energy.* Of 3,000 random joints with free ways of every kind 7 gain some, up to 23 times, and without drives 19, up to 3.6; on the backend's step 166, up to 574 times, and 56, up to 97. With no way over 2 m and none free beside one that is not:

  | 20,000 random joints | In-house | Backend |
  |---|---|---|
  | With drives, two in three | 11 gain, up to 33 times | 797, up to 11,400 |
  | None driven | 20, up to 256 | 8, up to 1.26 |

  The worst slide up to 2 m on a way with all turning free: a light body tumbles with a heavy one far out on it, and mending what the joint is off by adds speed. Plain ball joints gain too, up to 3.5 times. PHYS-68 mended all of these but the angles.
- *Slow motors fall asleep*, on both steps: one that wants 0.3 rad/s, or gains 2 rad/s² or less on its way, stops for good after half a second unless its bodies may not sleep.
- *The brake eats motors*, on the in-house step only. 100 kg that hang 1 m under a motor of 30 Nm that wants 6 rad/s reach 2.0, on the backend 6.0; a hanging swivel at 3 rad/s stops after 1.1 rad. PHYS-10c's brake was by the load and acted on every turn. PHYS-68 mended it.

**Hulls.** Once the backend goes, a hull from bare points is built by parry's `try_convex_hull`, called from `parry3d` itself and not through `rapier3d`, as `euc_physics_cook` does today. It is the code that builds them now, so no hull changes with the switch, and the shapes and queries of the engine's world
are parry's as well: it goes only when they do. `euc_physics` then takes `parry3d` as a direct dependency at the version that is pinned already, and `deny.toml` says so.

**Tests.** `tests/d6.rs`, on both steps: a weight's sag and swing on a spring; motors that spin up as their torque says, hold and give way; a chain of four driven joints at their most under 20 kg, never over 2 mm apart (130 mm on the backend's step); how far and how fast an end that gives throws a body
back, against small steps of the same equation; a body held by its drive alone; the kinds there were, to the bit; a swivel that turns 100 rad; a motor too slow to stay awake; waking, regions, refusals, entities and files; restores and workers to the bit. `tests/joints_random.rs` has D6 joints among its joints that contradict each other and its worlds, and
`boxes_on_a_d6_gain_nothing`: 3,000 joints with no way over 2 m and none that turns freely beside one that does not, none of which gains energy (of other seeds a few do, see above). `a_load_is_what_moves_the_body` has a driven D6, so one breaks as it should.

**Cost.** None for worlds without D6 joints: `bench_city_step` 19.5 ms before and after, by turns.

**Reviewed.** `reviews/phys11b-ruling.md` (Decision Maker, 2026-12-26): approved with five changes, all made. It also rules that PHYS-09c, 09d, 10a, 10b and 10c are done, each merged after a clean full check. Merged in PR 1194 after a clean check of every crate, and marked done as `reviews/phys69-ruling.md` has it.

**Spec.** Task slicing step 13.

### PHYS-11c A game may choose the in-house step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-68, PHYS-69, PHYS-70, PHYS-71, PHYS-73 | done |

**Scope.** `reviews/phys11c-route-ruling.md` (Decision Maker, 2026-12-26), which split the switch of the default off (PHYS-74). What was to be accepted before a game may have the step is ruled on there: the city's step on two cores, going back in time, vehicles' handling
(approved on traces; not driven by a person), lifts that crush, and loaded arms and tables as a fault that is left (PHYS-75).

**Built.**
- *The setting.* `physics.backend: engine` turns the whole in-house step on, in `PhysicsWorldDesc::from_settings`, `apply_settings` and `apply_cvars`. `rapier` stayed the default until PHYS-74. `physics.substeps` is that backend's only.
- *One speed limit* (`src/solve/limit.rs`): 400 m/s, as on the backend, and 1,000 rad/s, for every dynamic body, loose or on joints. A loose body is slowed in each substep before it is moved, and what the last bounce of a tick gave as the tick ends; its direction stays.
  Bodies on joints had 500 m/s and 5,000 rad/s, and keep their guard for straight speeds; one that turns too fast is slowed and its joints go on, or a motor would throw its wheel off. What begins a tick faster is slowed first, and bodies that joints tie together all by one share. Kinematic bodies and projectiles have no limit.
- *`MPSN` version 3 is fixed.* What the step keeps has a number of its own (1; 2 since PHYS-77) and its length before it, and another number is refused with `SnapshotMismatch`: PHYS-67 and PHYS-72 may change it by raising the number. A snapshot fits a world of the same substeps in a tick, which the in-house step does not take from `physics.substeps`.
  Versions 1 and 2 are as they were to the byte.
- *The gate.* `cargo run -p xtask -- test-physics-step`, a step of `xtask ci`, runs the suites of `euc_physics` and `euc_vehicles`, `prediction` of `euc_netcode` and `vehicle` of `euc_gameplay_net` once more on the in-house step, and `beside` and `unreached` in release. With `--affected` it runs what the change reaches.
  Five tests that assert the backend's default or bytes name its step themselves, so both runs pass whole.
- *Bench rows*: two cores for `bench_city_step`, `bench_nested_step` and `bench_heap_step`, and 64 bodies over the corner of four regions for `bench_snapshot_restore_in_contact`.

**Measured.** Release, one run on a cloud VM of four cores, in ms:

| | Backend | One core | Two | Four |
|---|---|---|---|---|
| City with ragdolls | 10.1 | 19.0 | 11.0 | 6.9 |
| City without | 7.8 | 12.0 | 7.4 | 5.3 |
| Heap of 1,000 | 1.7 | 3.2 | 2.1 | 1.6 |
| Heap of 4,000 | 15.5 | 20.4 | 14.8 | 12.3 |

| Taken and restored | Backend | In-house |
|---|---|---|
| 2,000 boxes in stacks | 0.26 | 0.95 |
| The same over the corner of four regions | 0.69 | 4.4 |
| 64 of them there | 0.01 | 0.09 |

The row of 0.1 ms for 2,000 bodies stays missed (0.30 apart, on this machine). PHYS-67 halved it, and it is still missed. What would meet it was found not worth building (PHYS-82c, closed); the row is a question of the budget for the owner (`reviews/phys82d-ruling.md`).

**Limits.**
- *A small thing that rolls fast slips.* A ball or wheel rolls no faster than 1,000 times its radius a second: 20 m/s for 2 cm, 5 for 5 mm. What is thrown faster slides and brakes down to that. `round_bodies_roll` asks for no more, and neither does a motor.
- *A slider whose load passes 400 m/s*, as on a carrier that is fast already, leaves its line, by up to 0.9 m in a second.
- *A client and a server on different steps* were let in. In a drive of ten seconds the client was put right two or three times, by 2 cm at the most. NETC-59 has them refuse each other.

**Tests.** `tests/limit.rs`: nothing goes over a limit by more than 0.1% after any step (loose, on joints, a ragdoll, pushed without end, struck, with and without regions); a body at 900 m/s and 3,000 rad/s goes on at the limits the same way; five links thrown at 600 stay within 0.08 mm of each other; a kinematic body goes as it is told; wheels that a motor asks for 1,050 to 100,000 rad/s stay within 2% of their radius of their axles.
`tests/sweep.rs` throws at 400 m/s too, and `at_the_speed_limit_none_goes_through` in `tests/unreached.rs` has none behind a wall. The golden hashes stand. `src/snapshot/by_hand.rs`: version 3 byte for byte, with regions and without, another number and a wrong length. `tests/physics.rs`: the setting, both ways.
`a_client_on_the_other_step_is_let_in_and_corrected` in `euc_gameplay_net`.

**Reviewed.** `reviews/phys11c-ruling.md` (Decision Maker, 2026-12-26): approved with four changes, all made: wheels at the limit, the environment of the gate, its approval, and texts. It approves the edit of `engine/ci/pre-merge.ron`.

**Done when.** `cargo test -p euc_physics -p euc_vehicles -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- test-physics-step`; `cargo run -p xtask -- ci --affected`. This changes `engine/ci/`, so the check before its merge tests every crate.

**Spec.** Task slicing step 13.

### PHYS-68 What bounces or hangs on a joint gains no energy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-11a, PHYS-11b | done |

**Built.** Provisional on: PHYS-11a, PHYS-11b. All on the in-house step only, which stays off by default.
- *Bounces.* A contact gave the speed that it met with back once at the end of the tick, point by point. A box that came down on one corner and then the next got both speeds back, and one thrown at 20 m/s in a room reached many times that.
  Now a contact bounces in the substep in which it is closed. Its points add up the energy that they take, and give back the restitution's square of it and no more, all with the same share of what they pushed.
  A contact that is still apart as the bodies have moved pushes nothing yet, or the bounce would begin before the wall. What was pressed already as the substep began does not bounce, or a stack would jump at each push.
- *Joints' brake* (`joint_brake`, PHYS-10c). What it had pushed was given again at the start of each substep, and after a knock it lagged behind the turning that it was to stop, and drove it. This was why thrown chains came apart by metres,
  and why bodies on joints that nothing drives gained energy (PHYS-11b's limits). It now begins with no more than it does for the turning there is.
- *What it brakes.* Nothing about the line that the load hangs along, so a swivel turns on, and no joint with a drive about any of its turning ways: that has what its drive says.

**Numbers.** Sixty bodies each in a closed room for 5 s, thrown at 5, 20 and 120 m/s, with restitution 0.8, 0.95 and 1 and friction 0, 0.3 and 1:

| | Before | Now | Backend |
|---|---|---|---|
| The most energy that any cube had, for its first (balls 1.00 throughout, planks 1.007 now) | 9 million times | 1.00 | 13.8 |
| Balls, restitution 1, no friction: all their energy after 5 s | 1.00 | 1.00 | 1.00 |
| Cubes, the same, at 5, 20 and 120 m/s | 1.3, 9.6, 184,000 | 1.00, 0.97, 0.14 | 1.01, 0.23, 1.21 |

| Twelve chains of eight capsules thrown at a floor, 5 to 150 m/s | Before | Now | Backend |
|---|---|---|---|
| The most that a joint is apart | 7.1 m | 0.56 m | 0.51 m |
| The most energy that one tick gives, for the first | 1.27 | 0.0004 | 0.016 |

| 10,000 random joints of two boxes: how many gain over 1%, and the most | Now | Backend |
|---|---|---|
| Ball joints | 0 | 17, 2.3 times |
| Hinges and ball joints with limits | 1, by 1.02% | 0 |
| D6, sliding as far as they like, none that turns freely beside a way that does not | 0 | 414, up to 11,400 times, with no slide over 2 m |

**Limits.**
- *Two free turns beside one that is not*: 8 of 10,000 such D6 joints still gain, up to 21 times. Their angles mean nothing near half a turn (PHYS-11b).
- *A corner that turns into a wall at 120 m/s* loses more than its restitution says: a cube that rubs on nothing keeps 14% after 5 s of it.
- Swings die away more slowly than they did where the brake did too much. A net of 7 by 7 with 100 kg dropped into it bounces for ten seconds, not five. In a chain of four motors at their most under 20 kg the joints are up to 7.6 mm
  apart for 1.6 (130 on the backend).
- *A drive of any strength switches the brake off.* A hanging bridge of 16 planks of 25 kg under 500 kg is still without drives. With a damper of 0.001 to 100 Nms on its hinges it trembles at 0.34 to 0.50 m/s and creeps 2 to 5 mm in 5 s
  (the backend's at 0.62 to 0.68, and 38 to 45 mm).
- *Heavy on light* goes deeper than before: a bouncy cube of 1 kg under one of 100 kg goes up to 85 mm into the floor for 35, and 21 for 5 at restitution 0.5 (116 and 97 on the backend).
- *A box that lands a little askew*, by 0.03 to 0.1 rad with friction 0.3, comes back to about half the height that its restitution says, or 0.7 at restitution 1 (0.7 to 0.96 on the backend).
- *Newton's cradle* works with gaps of 2 cm. With 1 mm or none the last ball leaves with 4.6 or 4.5 m/s of 5 and the first comes back at 1.2. The backend is exact at 1 mm and worse at none.
- *Friction does not count the bounce's own push*, as on the backend: a ball at 20 m/s along and 5 down, friction 0.2, restitution 1, keeps 19.0 m/s along where Coulomb says 18.0.

**Tests.** `tests/energy.rs`: what bounces, chains, a motor and a swivel under 100 kg, and a bouncy box under a plate (0.48 m/s at the most, 2,318 before). `boxes_on_a_d6_gain_nothing` lets its boxes slide as far as they like. Bounds that moved: `limbs_gain_nothing` 1.015 for 1.01,
`a_spent_motor_keeps_its_joints` 10 mm for 2.5, `a_net_carries_a_load` looks after 10 s for 5, and `nothing_goes_deeper_into_a_wall_than_it_did` wants one tick turned aside at any of its speeds, not at each: at 5 m/s none is, now
that nothing gains speed there. All other physics and vehicle tests, in release on both steps, fail only where PHYS-10b's table says so.

**Cost.** None to see: `bench_city_step` 19.9 ms for 19.5, by one run.

**Reviewed.** `reviews/phys68-ruling.md` (Decision Maker, 2026-12-26): approved with five changes, all made. Merged in PR 1194 after a clean check of every crate, and marked done as `reviews/phys69-ruling.md` has it.

**Spec.** Task slicing step 13.

### PHYS-69 Bodies on tiles, meshes and moving ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-68 | done |

**Scope.** On the in-house step, from PHYS-09c, 09d and 10d (`reviews/phys09c-ruling.md`, 3, 7, 8 and 9; `reviews/phys09d-ruling.md`):
- what a border of tiles costs a body, about 35 µs;
- poses on tiles that are pushed far too deep, or left in where rims do not quite meet;
- boxes under a load and at 12 m/s on rough tiles, where they still go a little deeper than on one field, and the boxes that sink in `beside`;
- kinematic ground beside static ground;
- PHYS-09d's boxes at rest in its suite;
- overlaps with a closed mesh that have no push, now that sweeps keep bodies out: closed or bounded;
- a steep fast cylinder that lands up to 52 mm deep.

One-sided meshes by the content's choice need a flag in the cooked format; file a package when content asks.

**Built.**
- *A body that turns.* How far ahead contacts are looked for went by how fast the body moves. A box that spins about a corner that touches put its other end up to 9 cm into the ground in one tick, as nothing was known there. Now it goes by what the turning adds too (`turns_out` in `src/world/step.rs`): what sticks out of
  the ball in the shape's middle goes that far about the centre, so a ball adds nothing. A hull and a compound have no such ball to go by and count whole. The ground beside a body is listed as far, or it would trip over seams. A body with `Ccd::Off` is looked at no farther
  ahead for its turning, as for its speed.
- *Contacts that hold nothing yet.* A triangle's contact that another one clears, or a tile's that the ground beside makes needless, was dropped with all of its points. Its points straight out of the ground, 5 mm off or more, are what a body that turns about the other contact comes down on. They stay, clear nothing else, and are pushed on only
  where the push is straight out of their own piece and of those beside it, and if the body reaches them in the tick (PHYS-57). A contact taken again at a tile's rim has its far points too. This changes what meshes and fields give, and so the golden hash of `composite_bits.rs`.
- *A corner in a wall.* A box a millimetre into a wall had its whole floor contact turned into the push of a floor piece's side at that one corner, and fell 7 cm into the floor. A push with a free place under it is no longer turned.
- *Moving ground.* Kinematic ground is weighed with static ground, where it is this tick. A box at 4 m/s went over the seam of two such slabs at 1.4 m/s; now it keeps its 4 to 0.02, with one slab moving or both, along, across, up and down, and is still stopped by a step. A box that turned over such a seam tripped too, and no longer does.
- *The cost of a border.* A contact is weighed where it was found, not where it is, so the answer stays while the body has moved under 0.1 mm since and the ground near it is the same. That is told by a stamp of that ground's places and shapes. It rests on nothing that a snapshot lacks: a restored world works it out again and comes to the same.

**Measured.** Release, on a cloud VM, on the in-house step.

- Boxes on rough ground, height up to 25 cm either way, over 3 cm deep for 10 ticks or more, of 1,800 a row:

  | | One field | Tiles | One mesh | Tiles of meshes | Backend, each |
  |---|---|---|---|---|---|
  | Let fall, before | 7 | 9 | 7 | 3 | 0 |
  | Let fall | 0 | 0 | 0 | 0 | 0 |
  | With a load of five times their weight let fall on them | 0 | 2 | 0 | 0 | 0 |
  | Thrown at 12 m/s | 0 | 0 | 0 | 0 | 0 |

  The test allows two. Of 600 other rooms, 7,200 boxes a row (the review's count):

  | | One field | Tiles | One mesh | Tiles of meshes | Backend, tiles |
  |---|---|---|---|---|---|
  | Let fall, before | 8 | 20 | 9 | 8 | 1 |
  | Let fall | 1 | 2 | 1 | 0 | 1 |
  | Loaded, before | 28 | 36 | 26 | 26 | 0 |
  | Loaded | 3 | 14 | 3 | 2 | 0 |
  | Thrown, before | 5 | 6 | 4 | 3 | 0 |
  | Thrown | 1 | 3 | 1 | 0 | 0 |

  They are up to 13 cm deep. All but one come out by themselves within half a second, that one stays 3.7 cm in, and none falls through. Loaded boxes were where this step was still behind the backend: PHYS-73 mended it.
- Over flush slabs and meshes 4 m long without friction, a box that turns on the spot at up to 40 rad/s keeps its spin, and of boxes, cylinders, capsules and hulls that tumble at up to 12 m/s none of 200 a row is pushed along the ground by over 0.02 m/s.
- Boxes at rest, all 72 rows of `beside`: none sinks lower than before PHYS-09d by over 1 mm, and all sleep. One sank 16 mm.
- `bench_tiles_step`, now on the in-house step, 1,000 bodies that each lie over a border: 26.2 ms for 52.6 before, 9.5 on one field. So a border costs a body 17 µs for 44, and one that rests much less. `bench_city_step` is as it was: 18.3 ms.
- The steep fast cylinder of PHYS-10b: 13 mm deep at most of 40, for 52.
- `impacts_on_a_ridge_tell_what_was_given` tells of 520 ticks for 964 before, as contacts no longer come and go. None is told too high. It asks for 400, to show that it sees enough.

**What is bounded and not mended.**
- *Poses on tiles pushed too far.* 7 of 24,000 poses over a ridge, a valley, a slope and a saddle, up to 2 cm deep, differ from one field, all on the saddle; the worst is pushed 122 mm where 18 would do. The solver pushes a body out at 3 m/s at most, so by 5 cm a tick, takes that speed away again, and looks anew each tick. 18,000 poses on rough tiles are all left clear.
- *Rims that do not quite meet* leave a pose up to 11 mm deep, 9 of 80,000 (PHYS-09d's count, not taken again).
- *Overlaps with a closed mesh.* PHYS-09c's bar stands: at most 1 in 10,000 has no push, and none less than 0.2 m deep. A sweep keeps out what goes more than half its thickness in a tick, and slower bodies are the contacts' to keep out. Whether a load can press one that far in was not tried. What a game puts there passes through.

**Tests.** `tests/beside.rs`: `boxes_loaded_stay_on_rough_tiles_of_fields` and `_of_meshes`, `boxes_thrown_stay_on_rough_tiles_of_fields` and `_of_meshes`, `a_box_slides_over_the_seam_of_moving_slabs`, `a_box_turns_on_the_spot_over_a_seam`, `what_tumbles_over_flat_pieces_is_not_pushed_along_them`, all on the in-house step whatever the environment asks for. `few_steep_fast_cylinders_land_deep` asks for less. A dumb-bell of `a_heap_of_every_shape_settles` rocks for 18 s and not 17.

**Reviewed.** `reviews/phys69-ruling.md` (Decision Maker, 2026-12-26): approved with five changes, all made. Bodies that turned tripped over flush seams before them. The golden hash is approved there: all of its change is the points that wait. It also rules that PHYS-10d, 10e, 53, 63, 64 and 11a are done, merged after a clean check. Merged in PR 1194 after a clean check of every crate, and marked done as `reviews/phys69-ruling.md` has it.

**Spec.** Task slicing step 13.

### PHYS-70 What sweeps left

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-11a | done |

**Scope.** From `reviews/phys11a-ruling.md`, 5, 9 and 10, and `reviews/seams-handling-ruling.md`, A1:
- a step with swept bodies allocates nothing, with fast bodies in `detection_alloc`;
- the one body-tick that goes 2 cm deeper for PHYS-57's rule is closed or accepted: with PHYS-57's harness of bodies turned aside none may be deeper by over 1 cm, at any speed;
- bodies pass up through a height field from below, which the backend mostly stops: say which is wanted.

**Built.**
- *No memory taken.* A warm step on the in-house step allocates nothing, where it did 12 times, in a world without kinematic bodies, of which every step makes a list on both steps. Pairs that end leave their lists to those that come, and what is told of a step is kept for the next.
  Only a step in which pairs come allocates: the backend's tree gathers those in a list that it makes anew and that grows by doubling, five times for 40 pairs. That goes when the tree does. `detection_alloc` holds all of this. Over 240 steps of 40 bodies that hit a wall at 90 m/s again and again, for a wall that is a box:

  | | Ball | Box | Hull | Cylinder |
  |---|---|---|---|---|
  | Before | 3,540 | 11,727 | not counted | 33,788 |
  | Now | 150 | 391 | 391 | 359 |

- *Cylinders*, or what meets one, are not swept by points. They are brought up to what they meet by the gap that is left, and not by the backend's search, which looks at both ends of the tick and works out how deep the piece would be in. A sensor counts as met within 1 mm.
- *A start near a wall.* A body that a contact has just stopped with one end lies within a few millimetres of the wall. It counted as touching from the start, was not swept, and its other end swung through. Now it is swept from there. What a load had pressed in as the tick began is still the contacts' to push out.
  Of 2,000 rods of 2 m by 6 cm thrown at a wall of 2 cm, at 3 to 250 m/s, an end comes out behind it so many times (`the_ends_of_rods_stay_before_a_thin_wall`); no middle does:

  | | Backend | Before | Now |
  |---|---|---|---|
  | Round | 333 | 507 | 101 to 129 |
  | Square | 456 | 814 | 76 |

- *The deeper tick* was that same start, and not PHYS-57's rule. In 5.8 million body-ticks of PHYS-57's harness at 10 to 250 m/s one is over 1 cm deeper with the rule than without, 10 cm at over 90 m/s; before it was 9, and 8 were less deep. 3,104 end over 2 cm deep for 36,668 before and 87,505 on the backend, and no middle goes Of loose bodies at 60 to 90 m/s alone it is more: 6 in 1.7 million on this build, and 8 since PHYS-74.
  through a wall. The harness's own 302,400 have none deeper by 1 cm, and its test asks for that. The one is accepted.
- *PHYS-11a's numbers now.* Of 61,440 bodies thrown at a thin sheet 3 end behind it, for 5 before. In a wedge of 15 degrees at 60 m/s 502 of 69,120 body-ticks are outside, for 1,260 before and 2,290 on the backend; in one of 30 degrees 9, for 112 and 2,246; in wider ones none. `bench_fast_boxes` is the same.
- *Under a height field is the inside of the ground.* So the contacts have it (PHYS-09b), and a body that goes up from there comes out, no faster than it came: `a_body_leaves_the_ground_of_a_height_field_upwards`. Nothing lifts one that does not go up, or not fast enough: a game puts back what it finds below. A ceiling, as of a cave or a
  tunnel, is a mesh. The backend's step turns most of them back, and they fall.

**Limits.** Long bodies can still end astride of a thin wall, and may stay so for many ticks, for their middle is held on its side.

**Reviewed.** `reviews/phys70-ruling.md` (Decision Maker, 2026-12-26): approved with five changes, all made. A sensor's millimetre is added to its code: the rule for walls told of one 4 mm away. Merged in PR 1194 after a clean check of every crate, and marked done as `reviews/phys69-ruling.md` has it.

**Spec.** Task slicing step 13.

### PHYS-71 Vehicles on the in-house step, and the tests that differ

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-68 | done |

**Scope.**
- PHYS-10b's table of tests that differ, one by one: the step is mended, or the test's own assumption is.
- An idle boat that nothing touches creeps by 24 cm a minute, for 6 mm on the backend.
- The ignored `a_light_plank_on_what_moves_carries_a_car` (`euc_vehicles`, `tests/ground.rs`, from VEH-16, `reviews/veh16-ruling.md`) runs and passes: a plank of 10 kg between a car and a lift or a truck holds the
  car within 10 mm.
- Whether a limit's spring counts the arm that it is on (`reviews/phys11b-ruling.md`).

**Built.**
- *The boat was not the step's fault.* What a body meets in the air or in water in a tick is worked out for the substeps that the tick has. `euc_vehicles` took
  `physics.substeps`, and the in-house step takes six. `PhysicsWorldDesc::substeps_in_tick` says how many there are, and the hull and the planner ask it.
- *The plank holds.* At rest the car is 4 mm lower than it should be, for 173 on the backend, on a lift and on a truck. While the ground gathers speed the dampers feel it late on so light a plank (VEH-16), so the
  car sinks 130 mm as that gathers 3 m/s in a second, and is up again within 10 mm 4 s later; on 50 kg 88 mm and 0.4 s. The test runs on the in-house step, bounds the squat at 150 mm and measures 10 from 4.5 s on.
- *A limit's spring counts the arm* where all three straight ways are locked: how easily the two bodies turn apart about each axis while the joint holds them at that point and in the ways of turning that are locked, with the two frames in line.
  So it is constant, and right however the arm lies: along the axis, square to it, or both, as on a hinge at the corner of a door. Two bodies alike that fold up together have none to add. What hangs on by other joints does not count.
  A joint that is bent far where its limit is swings at another pace: two like bars, near half a turn, 1.9 times slower. Put the frames in line where the limit is. `an_arm_counts_in_how_an_end_gives` holds the swing to 4%.
- *A body froze in its turning for a tick.* A joint that pulled with under 1e-38 (its rounding) took `1 / x` of that as nothing, and gave its body no turning at all for that tick. Found by the test above.
- *Tests that differed.*

| Test | Now |
|---|---|
| `seams`: `seam_property_ballistic` | Its reference takes the step's own substeps. The in-house step is held to under 0.3 of the drift and not to the bit: 3.1 mm for 11.2 |
| `beside`: `impacts_on_a_ridge_tell_what_was_given` | Over 800 ticks are told of; it is 844, and 1,500 on the backend. None tells too much |
| `detection`: `a_heap_of_every_shape_settles` | 17 s for 15. A dumb-bell on its round end rocks for longer, each swing smaller, and sleeps after 16 |
| `destruction_bulk`: `pieces_fly_over_a_region_edge` | A piece may lie on two others, to 1.3 m |
| `capabilities`: `a_car_with_a_burst_tyre` | Its known error is 0.169 in-house and 0.209 on the backend, each held |
| `planner`: `a_parked_vehicle_rides_along` | Rounded each tick it may wander 70 mm for 50, on both: 59 in-house, 46 on the backend. Not rounded both hold 20 |
| `net`: `a_landing_survives_rounding` | 2.0 degrees for the gravity cart in-house, 0.5 for all else: it bounces off its landing and touches down with one wheel a tick sooner or not. That is for this test's heights. Of 280 landings from 0.25 to 1.2 m six go over 0.5 in-house and two on the backend, by up to 3.6 and 3.7 |
| `net`: `net_roundtrip_drift` | In-house one start may end over 50 mm or 0.5 degrees off, where the two end in different gears, and none over 0.1 m or 1 degree. The SUV's gearbox shifts up in one and not in the other, half a millimetre apart. Of its starts from tick 90 to 103 all but one do that, and end up to 110 mm off |

**Left.** Whether players see the cart's landings or the SUV's shift when the server's state comes in was judged from traces: no more than on the backend (`reviews/phys11c-route-ruling.md`, 4). A band about the gearbox's threshold would be better, on either step: file it if a game shows it.

**Reviewed.** `reviews/phys71-ruling.md` (Decision Maker, 2026-12-26): approved with six changes, all made. Merged in PR 1194 after a clean check of every crate, and marked done as `reviews/phys69-ruling.md` has it.

**Spec.** Task slicing step 13.

### Cloth, ragdolls and destruction calls, split (was PHYS-12 and PHYS-13)

Split on 2026-12-23 (`reviews/physics-vehicles-recut-ruling.md`, 3), so that what does not need the in-house
solver does not wait for it.

### PHYS-12a XPBD cloth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | — | done |

**Goal.** Capes, flags and banners that move with their owner, hang, blow in the wind and stay outside
the bodies near them, inside the `bench_cloth_40` row, with the same bits on every run. CHAR-11 draws
them.

**Read first.** [physics.md](../../modules/simulation/physics.md): "Cloth and soft bodies", the
`ClothSim` sketch under "API sketch", the step pipeline's cloth row, the cloth budget row, PHYS-D3 and
PHYS-D10. `reviews/physics-vehicles-recut-ruling.md`, 3. `Skinning::set_deformed` in
[geometry.md](../../modules/rendering/geometry.md), which draws the result.

**Change.** New files only, `src/cloth.rs` and `src/cloth/` in `euc_physics`, and their exports. Cloth
shares nothing with the rigid backend and works on either.

**API.** `ClothMesh`, `ClothAttachment`, `ClothDesc`, `ClothSim::{new, step, positions, set_frame,
set_attachment, teleport, reset, set_quality}`, `ClothCollider`, `ClothShape::{Sphere, Capsule,
Convex}`, `ClothPlane`, `ClothQuality`, and the limits as constants.

**Steps.**
1. Build: weld vertices at one position, find edges, folds and masses, and tether each particle to its
   nearest attachments along the edges. Refuse a mesh, compliance or attachment that is not finite or
   out of range.
2. Step: per substep predict, project stretch, folds and tethers with compliance, push out of the
   colliders, find velocities. Wind once a tick. No allocation, no `unsafe`, no transcendental.
3. Moving frames: attachments and colliders reach their end-of-tick poses evenly over the substeps; the
   origin follows the frame; a teleport carries the cloth.
4. `physics.cloth_quality` scales the substeps.
5. The gallery, its golden, and `bench_cloth_40`.

**Tests.** In `tests/cloth.rs` unless named:
- Shape: `a_new_cloth_is_its_mesh_in_authored_order`, `a_hanging_sheet_settles_without_stretching`,
  `compliance_makes_cloth_stretchier_and_stiffer_to_fold`, `a_creased_rest_shape_keeps_its_crease`,
  `long_range_attachments_hold_a_cape_in_a_violent_move`, `seam_vertices_at_one_place_move_as_one`,
  `both_sides_of_a_seam_may_be_attached`.
- Contact: `cloth_stays_outside_every_shape`, `a_moving_collider_pushes_and_drags_but_does_not_throw`,
  `a_struck_scrap_goes_no_faster_than_what_struck_it`, `friction_carries_a_sheet_on_a_moving_plate`,
  `a_draped_sheet_does_not_pass_through_itself`.
- Air: `wind_lifts_a_flag_and_no_wind_blows_it_apart`,
  `free_cloth_falls_no_faster_than_the_air_lets_it`.
- Frames: `attachments_reach_their_targets_and_can_be_moved`,
  `the_origin_follows_the_frame_and_changes_nothing`, `a_teleport_carries_the_cloth_as_it_hangs`.
- Refusals: `bad_input_is_an_error_and_moves_nothing`.
- Settings: `quality_scales_the_authored_substeps`.
- Determinism: `forty_capes_are_the_same_bits_on_any_number_of_workers` (serial, 0, 1, 3, 13),
  `a_clone_steps_on_as_the_original_does`, `cloth_gallery_matches_its_golden`.
- `src/cloth/build.rs`: `no_block_has_a_particle_twice`.
- `src/cloth/contact.rs`: `a_push_apart_adds_no_speed_and_keeps_momentum`,
  `parting_particles_keep_their_speed`, `the_buckets_find_what_a_search_of_every_pair_finds`.
- `tests/cloth_alloc.rs`: a warm step allocates nothing.
- `bench_cloth_40` (ignored).

**Settings.** `physics.cloth_quality` becomes live.

**Done when.** The tests pass and a person has approved the gallery. `bench_cloth_40` on the reference
machine is carried to VER-20 (`reviews/vehicles-cloth-ruling.md`, B7): over 1.0 ms there reopens this
package, and between 0.6 and 1.0 ms is a budget question for a person.

**Review.** No NaN gets past the boundary; the block packing never puts one particle in two lanes of a
block; contacts do not add speed; nothing depends on the worker count.

**Spec.** Task slicing step 14.

**Built (review).** `src/cloth.rs` is the API, `src/cloth/build.rs` makes the constraints,
`src/cloth/solve.rs` steps them, `src/cloth/collide.rs` is contact with colliders and
`src/cloth/contact.rs` the cloth's contact with itself. Only `lib.rs` and `Cargo.toml`
changed besides.
- **Solver.** One projection of each constraint per substep, 8 substeps authored by default. Links and
  folds are packed eight to a block with no particle twice in a block. The arithmetic is `+ - * /` and
  square roots, and debug and release builds give the same golden.
- **Folds.** Bending holds the point where the edge crosses the line between the far corners, a linear
  sum of the four particles. The usual distance between the far corners was built first and dropped: at
  the flat pose it has no resistance to first order, and a held 0.3 m sheet drooped 0.245 m with a
  1e-4 m/N fold against 0.262 m for a limp one.
- **Contact.** A collider carries its velocity, and each substep sees it on its way to its final pose.
  A particle pushed out takes the collider's velocity plus what friction leaves of its slide, so it is
  never thrown.
- **Self-contact.** `ClothDesc::self_collision`, off by default. Once a tick a hashed grid lists the
  pairs of particles that may meet, and each substep keeps every pair 0.55 of the longest edge apart
  (or their rest distance, if that is less), which is nearer than a particle needs to slip through a
  triangle. The first gallery had none, and a person turned it down: the sheets' corners and the
  curtain's edge had folded through themselves, 122, 50 and 32 crossings of an edge and a triangle.
  Now they have none at any tenth tick (the test looks at every thirtieth). The draped 28 × 28 sheet takes 0.61 ms a tick on one thread
  against 0.25 ms without. Only the pair list can grow in a step, and only past 24 pairs a particle.
- **Stiffness.** `bend_compliance` defaults to 0.5 m/N, from 1.0, against small crinkles.
- **Budget.** `bench_cloth_40`, release: 40 walking capes of 20 × 30 particles at Medium (4 of 8
  substeps), 7 colliders and wind each, one job a cape. Eight rounds of 200 ticks with 3 workers and
  the caller on a shared 4-vCPU host (family 6 model 207 stepping 2, load 1.4 to 2.0): medians 1.00 to
  1.28 ms. **That host is over the 1.0 ms hard limit and the 0.6 ms target.** One thread takes 3.27 to
  3.98 ms (`measure_cloth_40_serial`), 82 to 100 µs a cape, so 14 workers should need about 0.3 ms:
  an estimate, not a measurement. By instruction count about a third of a tick is folds, a fifth
  stretch and a tenth each tethers and wind; the loops are vectorised for the baseline target
  (SSE2).
- **Gallery.** Six scenes: a pleated curtain, a flag in 8 m/s of wind, a cape walking and running, a
  sheet over a sphere and one over a box. `tests/golden/cloth_gallery.txt` holds the hash of each
  scene's final bits, its worst edge stretch and its box; `EUC_CLOTH_GALLERY_DUMP=<dir>` writes the
  meshes as OBJ. The curtain is drawn along its hooks over a second; the first one moved them in one
  tick, which stretched an edge 1.54 times against 1.04 now.

Differences from the sketch:
- `mesh` is the plain `ClothMesh` (the recut ruling), and `ClothDesc` also has `max_stretch`, density,
  thickness, friction, damping, drag and gravity.
- `step` returns a `Result`: the caller's wind and colliders are checked, and an error moves nothing.
- The frame, attachment and teleport calls are new, since the sketch had no way to move a cape's
  owner.
- `ClothDesc::self_collision` is new.
- Shear has no compliance of its own; a triangle's edges resist it.

Limits: with self-collision folds stay a little over half an edge apart, so a coarse mesh folds
thickly, and layers closing faster than about twice that a tick (2 m/s for 3 cm edges) still pass
through; without it they always do; a creased rest shape keeps the size of a crease
and not its side, so one pushed through flat rests reversed; a frame that moves over 16 m in a tick
carries the cloth instead of dragging it; a collider's turn within a tick
is not followed, only its move; contact is per vertex, so a shape smaller than a triangle can poke
through; an edge stretches for a few ticks when contact or a hard start pulls on it (worst in the
gallery 1.25 times, the running cape). Soft bodies are not in this package.

Still open:
- Person check: done. A person approved the gallery on 2026-12-23
  (`physics-vehicles/cloth-gallery-2.png` on the project mount), after turning the first one down (see
  Self-contact).
- Carried to VER-20: `bench_cloth_40` on the reference machine (14 workers) against 0.6 ms and the 1.0 ms
  hard limit.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E, the cloth gallery approved by a person; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### PHYS-12b Ragdoll drives

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-05 | done |

**Goal.** A ragdoll that follows an animated pose with a chosen strength, goes limp, comes back, and can
be read out in the same space, so ANIM-12 can blend both ways. On the current backend, with or without a
region grid.

**Read first.** [physics.md](../../modules/simulation/physics.md): "Ragdolls" under "API sketch", feature
17 and the animation row of the integration table. `reviews/physics-vehicles-recut-ruling.md`, 3. PHYS-05
and PHYS-06e here. "Physical animation" in [animation.md](../../modules/simulation/animation.md), the
caller.

**Change.** `src/ragdoll.rs`; a new `src/world/drives.rs` for the backend's side; exports.

**API.** `RagdollDrive { frequency_hz, damping_ratio }` as `RagdollDesc::drive`; `RagdollPose { position,
rotations }`; `PhysicsWorld::set_ragdoll_drive_targets(&Ragdoll, &[Quat], strength)` and
`ragdoll_local_pose(&Ragdoll, &mut RagdollPose)`; `Ragdoll` keeps its `parents`, `drive` and
`joint_inertias`; `MAX_RAGDOLL_DRIVE_HZ`.

**Steps.**
1. Turn a target (a bone's rotation in its parent bone's space) into the backend's three angular motors,
   inside the joint's limits.
2. Scale each spring to what the joint carries, so the frequency and damping ratio mean what they say.
3. Wake the bodies only on a change. Refuse bad targets, counts, strengths and stale handles, changing
   nothing.
4. Read the pose back as local rotations.
5. Route each joint to its region. Check that a drive crosses an edge with its joint.
6. Check determinism before anything else is kept: if the motors fail it, stop and fold into PHYS-12c.

**Tests.** In `tests/ragdoll_drive.rs`. A tolerance is the angle of the worst joint from its target.
- Tracking: `a_driven_ragdoll_holds_a_pose_against_gravity` (0.05 rad from 0.5 s on),
  `a_driven_ragdoll_follows_a_moving_pose` (0.25 rad at one swing a second),
  `strength_sets_how_far_a_ragdoll_sags_and_zero_is_limp`, `drives_add_no_momentum`,
  `a_target_outside_the_limits_rests_at_them` (0.03 rad at rest, 0.25 rad past on the way).
- Blending out: `a_limp_ragdoll_is_driven_back_to_an_animated_pose_without_a_jump` (0.06 rad at the end,
  no joint over 0.2 rad in a tick), `a_ragdolls_own_pose_as_targets_holds_it`.
- Sleep: `a_held_pose_sleeps_and_a_new_one_wakes_it`, with and without a grid.
- Refusals: `bad_drives_are_refused_and_change_nothing`.
- Determinism: `driven_ragdolls_replay_bit_for_bit` (six in a heap, 0, 1 and 3 workers, and after a
  restore, with and without a grid over a seam), `a_full_snapshot_restores_the_drive`,
  `resimulation_from_a_body_state_replays_when_given_its_targets_again`.
- Regions: `a_driven_ragdoll_follows_its_pose_over_a_seam`, `a_ragdoll_hung_on_a_seam_holds_its_pose`,
  `targets_given_once_cross_a_seam_with_the_ragdoll`.

**Settings.** None. The drive is content, in the ragdoll's description.

**Done when.** The tests pass, and debug and release builds print the same hashes from
`driven_ragdolls_replay_bit_for_bit`.

**Review.** A refusal changes nothing; an unchanged target wakes nothing; no motor state lives outside the
backend's joint; the target is reached exactly, not one axis at a time.

**Spec.** Task slicing step 9; [animation.md](../../modules/simulation/animation.md) task slicing step 10.

**Built.**
- **The motors are deterministic**, so this does not fold into PHYS-12c. The heap gives the same bits with
  every worker count, after a restore, and in debug and release builds, with a grid and without. Nothing
  here compares platforms.
- **Exact targets.** The backend measures each axis as twice the arcsine of that component of the relative
  rotation. The target is given in that measure, so the three springs rest together at the target. In
  free flight the worst joint ends 4e-6 rad from it.
- **Scaled springs.** The backend can scale a motor to the two bodies it joins, but not to what hangs from
  them. Built that way first, a 12 Hz, critically damped thigh swung past and was still 0.10 rad off after
  0.5 s. Each spring now has the inertia about its joint of the lighter side of the ragdoll at rest, found
  at spawn, and the same check reads 0.022 rad.
- **Limits.** A target outside a joint's limits moves to them. Springs toward the raw target took a thigh
  0.54 rad past its limit; now 0.17 rad for a few ticks and 0.02 rad at rest. What is left is the
  backend's: its limits give at speed with 4 substeps, driven or not (0.43 rad for an undriven kick,
  0.11 rad with 16).
- **Measured at the default 12 Hz.** 0.022 rad holding a pose under gravity, 0.12 rad behind a pose
  swinging at up to 5.7 rad/s, joints open by at most 1.2 mm. Coming back from limp over half a second:
  0.72 rad to 0.013 rad, at most 0.08 rad in a tick.
- **Regions.** A drive lives in the backend's joint, so PHYS-06e's transfer carries it and `seams.rs`
  needed no change. Thrown over a seam at 20 m/s, a ragdoll tracks as in one region to 1e-5 rad and stays
  within 0.07 mm of its path.
- **Snapshots.** A full snapshot keeps the drive. A body-state snapshot does not; the caller gives the
  targets again each tick. With its own bones not colliding, a ragdoll then replays bit for bit.

Not here: nothing drives the first bone, so balance and moving the ragdoll about are the caller's. A pose
snapped by about 0.6 rad at full strength can swing up to 0.2 rad past before it settles, in about
0.3 s; raise the strength over some ticks instead. Blending into a `Pose` is ANIM-12.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### PHYS-12c Ragdolls on the in-house solver

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-11c, PHYS-12b | done |

**Scope.** The same ragdoll API on the in-house solver's D6 joints. Gate: ragdoll pile stability, and
a hard snap passes a joint limit by at most 0.05 rad (0.17 on the backend PHYS-12b uses).

**Spec.** Task slicing steps 9 and 12.

**Built.** Nothing in `src/ragdoll.rs` changes: a ragdoll's joints are ball joints with limits, which the in-house solver
takes as six ways each, three locked and three between stops, and as springs when the ragdoll is driven. PHYS-10c and PHYS-11b
built that. What was missing was the 0.05 rad.

*Why limits gave.* A substep solved the joints, then pushed out of what is touched, and then moved the bodies. A contact does
not know what a limb hangs on, so the ground stopped a landing calf by turning it past its knee, and the joint was heard only
after the move. Of 1,200 ragdolls thrown, struck or flung at a wall 142 went over 0.05 rad, by up to 0.28.

*What it does now.* Joints and contacts are gone over again before the move, as long as the contacts change a body by
more than 0.2 m/s or 0.4 rad/s, and eight times at the most (`Settings::pull_passes`, `pull_even`). What lies still
is gone over once, as before. Islands without joints or without contacts are as they were, bit for bit.

*What was tried.* Twice and always: 56 of the 1,200 stay over. Joints last, after the contacts: none is over, but the bodies go up to 60 mm
into the ground, for 7 mm now. A faster pull back into the limits changes nothing.

| In-house step | Before | Now |
|---|---|---|
| Of 1,200, over 0.05 rad | 142 | 0 |
| The farthest past a limit, rad | 0.28 | 0.034 |
| The farthest that a joint opens, mm | 85 | 68 |
| The deepest in the ground or the wall, mm | 16 | 7 |
| Heap of 30, half asleep after (160 ways), s | 4.6 | 4.6 |
| The same, over 7 s | 2.5% | 1.3% |
| The same, processor time | 157 s | 168 s |

On the backend's step 1,199 of the 1,200 go over, by up to 1.2 rad.

*What a landing costs.* 7% is over the whole fall of a heap. Where 60 ragdolls land together at 8 m/s the mean step rises by about a fifth and
the dearest twentieth of the steps by about half. A substep takes at most 12 passes where it took 5, and 20 where it took 13
under a heavy load. What is crushed for good goes on taking them. Sixteen before the move would leave 2 of 7,040 ways over 0.05 rad
in place of 7, and take the dearest twentieth from about 23 to 30 ms, so it is eight.

**Limits.** Of 16,000 other ways, driven ragdolls and the corner of four regions among them, 13 go over 0.05 rad, the farthest by 0.094. Nine of those
start at up to 20 m/s and 60 rad/s along each axis, or twice that for one struck bone; slower ones are among them too, one at 3 m/s.
Most go over because the eight passes run out before joints and contacts agree: of 7,040 ways 7 are over with 8 passes, 4 with 12
and 2 with 16. That a limit is worked out for small turns may explain what is left, but that is not shown.

**The gate is met** (`reviews/phys12c-ruling.md`, the Decision Maker's): the snap by `a_target_outside_the_limits_rests_at_them`, 0 rad past, which it
was before this change too, and the piles by `ragdoll_pile_settles` and `a_heap_of_ragdolls_sleeps`.

**Tests.** `hard_knocks_stay_within_the_limits` (640 ways in release, half of them over a corner), `ragdoll_pile_settles`
(24 ways in one region and 24 over a corner, half asleep within 4.2 s and all within 6.3), `ragdoll_joint_limits_hold` and
`a_target_outside_the_limits_rests_at_them`, with 0.05 rad on this step and looser limits on the backend's. `a_heap_of_ragdolls_sleeps` was there.
`hard_knocks_stay_within_the_limits` is the one that fails without the change.

### PHYS-13a Destruction bulk API

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-06e | done |

**Goal.** What DEST-04 asks of physics: a static turns into chunks, chunks come off as bodies, and many
bodies are made, removed, frozen and let go in one call. The static may be one part of a cell's batch. In
a grid world too, with pieces made on either side of a region edge.

**Read first.** [physics.md](../../modules/simulation/physics.md): "API sketch" and "Evolution path".
`reviews/physics-vehicles-recut-ruling.md`, 3. PHYS-06b, PHYS-06e, PHYS-08 and PHYS-20 here. "Runtime
activation", "Debris lifecycle" and "Performance budgets" in
[destruction.md](../../modules/simulation/destruction.md), the caller.

**Change.** New `src/world/bulk.rs` (one region) and `src/world/bulk_grid.rs` (routing). Parts taken out
of a batch in `src/world/batches.rs` and `src/static_batch.rs`; query trees that lose entries in
`src/query.rs`; cover by the list in `src/rewind.rs`. Small hooks in `src/world.rs`.

**API.** On `PhysicsWorld`, each returning a `Result`:
- `replace_static_with_compound(collider, children)`, `replace_statics_with_compounds(swaps)`: the
  children's handles, in order.
- `detach_children(children, body)`, `detach_groups(groups)`, `create_bodies(list)`: a
  `BodyParts { body, colliders }` each.
- `remove_children(children)`, `destroy_bodies(bodies)`.
- `freeze_to_count(bodies, keep)`, `unfreeze_bodies(bodies, most)`: which bodies turned; `is_frozen(body)`.
- `PreparedStaticBatch::prepare_part_removal()`, on any thread.

**Steps.**
1. Cut a batch's backend compound into pieces of at most 64 children the first time a part is taken, or
   ahead of time. A later part rebuilds one piece.
2. Take entries out of a query tree without building it again. Give a compound a tree of its own, so
   the loose statics' tree stands.
3. Swap, detach, create and remove, each checked whole before anything changes.
4. Freeze by count, sleeping bodies first, in the caller's order of importance. No clock decides.
5. Put what is taken into the rewind window's cover, and raise `GeometryChanged`.
6. Route by region: a piece starts in the region its position is in, whatever region its wall was in, and
   ghosts and seam copies follow.

**Tests.** In `tests/destruction_bulk.rs`, each on a world without a grid and on one whose edge runs
through the scene, except where a name says otherwise.
- Swaps: `a_part_of_a_batch_becomes_a_compound`, `the_backend_loses_exactly_the_parts_taken`,
  `cooked_parts_can_be_taken`, `a_loose_static_keeps_its_body_and_entity`,
  `a_later_break_wakes_only_what_is_near`, `contact_events_follow_the_chunks`.
- Chunks: `chunks_let_go_keep_their_place_and_weight`, `pieces_fly_over_a_region_edge`,
  `a_piece_of_one_region_rests_on_a_compound_of_the_other` (grid only).
- Bodies: `many_at_once_is_the_same_as_one_by_one`, `slots_come_back_to_the_pool`,
  `destroying_joined_bodies_takes_their_joints`, `freezing_goes_by_count_and_holds_weight`,
  `a_compounds_joints_go_with_its_last_chunk` (the joint in the compound's region and in the other).
- Rewind: `a_rewound_view_sees_the_wall_that_stood`, `a_rewound_view_sees_a_crate_through_its_freeze`.
- Refusals: `a_refused_call_changes_nothing`, `a_refusal_leaves_an_entity_its_body`,
  `a_part_past_the_range_is_refused_whole`.
- Cost by count: `a_break_builds_no_tree_over_the_other_statics`,
  `an_unprepared_first_cut_is_logged_in_development`.
- Determinism: `any_order_of_calls_replays_and_leaves_queries_right` (six seeds, 0, 1 and 3 workers, a
  restore half way; the bodies' hash, what queries find and how far probes reach, every turn),
  `a_restore_brings_a_broken_batch_back`.
- `bench_destruction_bulk` logs `bench_activate_chunks_40` and `bench_let_go_chunks_200`, the two rows
  of physics' own (`reviews/destruction-kernel-ruling.md`, B). The rest is printed only.

**Settings.** None. Counts are the caller's (`destruction.max_active_debris`).

**Done when.** The tests pass, and the bench is recorded here beside DEST's rows.

**Review.** A refusal changes nothing; no collider is in two query trees; a snapshot holds a broken batch
whole; nothing depends on the time a step took.

**Spec.** Evolution path v2; [destruction.md](../../modules/simulation/destruction.md).

**Built.**
- **Batches break part by part.** Queries lose the part at once. The backend's one compound for a layer
  and material stays until a part of it is first taken, so cells that nothing breaks are as PHYS-06b left
  them, bit for bit. The first cut wakes what touches the batch; a later one wakes only what touches its
  piece. Each piece has a fixed backend body of its own, because the backend takes every collider of a
  body that gains one for changed, and woke what touched any of them.
- **New handles.** A detached chunk gets a new collider handle, returned in order, so an old handle never
  names something that moves. A compound made for a batch part has a body of its own, which goes with its
  last chunk. A loose static's children go on its body, which stays.
- **Frozen is static**, not kinematic as destruction.md had it: a frozen body holds weight, rests in the
  static query tree and costs a step 0.03 to 0.05 us while anything moves. Frozen while awake it stays on the
  backend's active list until it is let go or removed: about 0.26 us a step each, against 1.6 us awake.
  The in-house step has no such list (PHYS-13b).
  It cannot be teleported. Joined, held, kinematic and static bodies are refused.
- **The pool is the backend's slots.** Bodies removed give their slots to the next ones made; no dormant
  bodies are kept.
- **A static compound has no mass** (`mass` reads 0); its chunks weigh what their materials say once let go.
- A body-state snapshot from before a freeze does not bring that body back; a full snapshot does.
- **Refused while planning.** Every body's description is checked before the first is made. A batch's
  part past the 4,096 m range of the world that would hold its compound is `OutOfRegion`.
- **An unprepared first cut warns** in the log of a development build, once a batch.

Medians of 15 on a shared 4-core cloud container, one job worker, to the end of the next `query()`; the
edge column has the region edge through the middle. `cargo test --release -p euc_physics --test
bench_destruction_bulk -- --ignored --nocapture`.

| What | One region | On a region edge | DEST's row |
|---|---|---|---|
| 40-chunk activation in a 5,000-part cell | 0.061 ms | 0.111 ms | 0.04 ms, hard 0.1 ms |
| The cell's first, with `prepare_part_removal` | 0.134 ms | 0.327 ms | the same |
| The cell's first, without | 1.58 ms | 1.76 ms | the same |
| 200 chunks let go as 200 bodies | 0.52 ms | 0.89 ms | 0.5 ms, hard 1.0 ms |
| 500 parts swapped for 8 chunks each | 6.5 ms | 11.0 ms | 0.3 ms, hard 1 ms |
| 1,000 bodies made together (one by one) | 0.87 ms (3.3 ms) | 1.75 ms (9.6 ms) | |
| 1,000 bodies removed together (one by one) | 0.47 ms (2.3 ms) | 1.22 ms (24 ms) | |
| 1,000 bodies frozen | 0.97 ms | 1.23 ms | |
| A step with 1,000 awake, asleep, frozen | 1.56, 0.010, 0.008 ms | 2.72, 0.180, 0.008 ms | |

- **Short of physics' rows** (`reviews/destruction-kernel-ruling.md`, B, ruling 3), each judged on the
  reference machine at the worse of one region and an edge, and carried to VER-20. Both are missed here,
  on the edge, by the table above and by the logged medians of a run beside other builds:

  | Row | Target | Hard limit | Table | Logged |
  |---|---|---|---|---|
  | `bench_activate_chunks_40`, a later cut | 0.03 ms | 0.075 ms | 0.111 ms | 0.089 ms |
  | `bench_activate_chunks_40`, the cell's first | 0.03 ms | 0.075 ms | 0.327 ms | 0.258 ms |
  | `bench_let_go_chunks_200` | 0.35 ms | 0.70 ms | 0.89 ms | 0.749 ms |

  The bench logs the slower of the first cut and a later one. The first gets no looser row: PHYS-56. In
  one region a later cut is inside the hard limit (0.048 to 0.061 ms) and so are the 200 chunks (0.52 to
  0.59 ms). An unprepared cut has no row.
- **Short of DEST's rows.** They are the whole module's, on the console baseline, and this is physics
  alone on that container, so they decide nothing yet. A 40-chunk activation misses the 0.04 ms target in
  one region and the 0.1 ms hard limit on a region edge; a cell's first misses the hard limit in both,
  even prepared. 200 chunks are at the target in one region and near the hard limit on an edge (worst
  1.04 ms). 500 damaged props swapped as a cell streams in miss the hard limit 6 to 11 times over: about
  1.6 us a chunk, much of it the backend's own insert. They go through batch staging instead, off the
  thread: the chunks of props already damaged are parts of the cell's batch, which costs one insert and
  no swap (0.04 ms for 5,000 parts, PHYS-06b). Accepted (ruling 2); its conditions are in DEST-04 and
  DEST-08, and those on frozen debris (ruling 1) in DEST-07.
- `bench_cell_insert` still reads 0.024 ms against its 0.2 ms row.

Not here: debris LOD and `bench_debris_20k` (PHYS-13b). Nothing calls this yet (DEST-04).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `d5b1a6de4` (pull request 1149). Every dependency is `done`.

### PHYS-13b Debris at scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-13a, PHYS-10d, PHYS-53 | done |

**Scope.** A body frozen while awake leaves the solver's active list at once (it costs about 0.26 us a
step until then, PHYS-13a). `bench_debris_20k` and debris LOD on the in-house solver. A step-time trigger for the
LOD is client-only and cosmetic; authoritative freezing uses counts.

From `reviews/phys53-ruling.md`: when the bodies of a group past its region's margin come to a new 64 m square, the step works out the bounds of every loose
static (`sync_far_statics`), 6.7 ms with 40,000. Keep those bounds, or an index of them, and measure frozen debris together with such a group.

**Spec.** Evolution path v2.

**Built.**
- *What lies frozen is passed over* (`Own::mobile`, `src/world/step.rs`). The in-house step has no active list, so a body frozen while awake leaves nothing behind; with `physics.backend: rapier` it stays on that one's as before. But it went over every near pair five times in a tick, those between two frozen pieces too, for as long as anything in the world moved. Now those are left out until one is let go, given another collider or taken away, and a static body to which nothing was done is looked at once.
- *A long group looks only at its new ground* (`sync_far_statics`, `src/world/seams.rs`). When a 64 m square comes or goes, the bounds of a loose static are worked out only if it reaches that square. Every loose static is still passed, more cheaply: no index is kept, so nothing is added to a snapshot.
- *`DebrisLod`* (`src/debris.rs`): from how long each step took it says how many pieces may move, for `freeze_to_count`. Three steps in a row over the target cut them, to nine tenths of the target by what a piece costs, and to no less than half at a time. After 60 with room a quarter more may move. It is for what a client shows only, and says so: a server or a replay freezes by a count.
- *`bench_debris_20k`* (`tests/bench_debris.rs`), and the two scenes below.

**Measured.** Release, a cloud container of 4 cores with three debug programs beside it, so all but the ratios are too long:

| | Before | Now |
|---|---|---|
| A step on one core, all but ten frozen once they slept, and one let go: one moves | 7.3 ms | 1.03 ms |
| All but ten frozen as they flew, and one let go: eleven move | 4.5 | 2.6 |
| Nothing moves, frozen once they slept | 1.55 | 0.68 |
| Nothing moves, frozen as they flew | 0.89 | 0.67 |
| A joined train comes to a new square, 40,000 frozen pieces none of which are there: more than any other step | 5.0 | 1.7 |
| The same with 2,400 pieces in the square, which are copied | 11.1 | 8.1 |

**The row is missed, by far. Accepted for this package, and carried** to PHYS-14 (GPU cosmetic debris) and VER-20 (the figure on the reference machine). It stays as it is: about 20,000 active bodies near the player is a hard requirement of the module's scope. 20,000 pieces that all move take 212 ms a step here on one core and 153 on four busy ones, for 3.0 and at most 4.5 on 14 cores. That is 10.6 µs a piece on one core; shared perfectly over 14 it is still 15 ms, so no tuning of this step closes it. Open, for Ollie: are the 20,000 meant for the CPU's step, or for GPU debris with a smaller row for the CPU?

A client's `destruction.max_active_debris`, 1,500, is not shown to be safe either: over the first 60 ticks of such a storm a step takes 11.3 ms on one core and 7.4 to 9.7 on four busy ones (medians).

With `DebrisLod` at 4.5 ms the 20,000 are under it in 35 to 38 ticks, with 88 to 135 left to move. The frozen ones take 1 to 2.6 ms of that themselves.

**Not here.** Each static body is still read once or twice in a tick, 0.03 to 0.05 µs, for the bodies are the backend's. It stays so (PHYS-82c, closed).

**Tests.** `what_lies_frozen_is_passed_over_without_a_trace` (`tests/destruction_bulk.rs`): 12 heaps that are frozen, let go, struck, given colliders and taken away at random, without regions and over an edge, have the same bits and events in every tick as with everything looked at (`faults::set_all_pairs`). `a_long_group_finds_statics_that_reach_its_new_ground` (the same file): a train 200 m long over sills up to 50 m from the middle of their turned bodies, against the same; it fails when a static's reach is left out. The unit tests of `src/debris.rs`.

**Ruling.** Approved with changes, all made (Decision Maker, 2026-12-27): `reviews/phys13b-ruling.md`.

**Done when.** Both tests above pass; the missed row is recorded and carried; `cargo test -p euc_physics -p euc_vehicles` on both steps; `cargo run -p xtask -- ci --affected` on the final commit; PHYS-13a, PHYS-10d and PHYS-53 are `done`.

### PHYS-14 v3: articulations and shard handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | PHYS-13b | todo |

**Scope.** Reduced-coordinate articulations, GPU cosmetic debris, cross-shard body handoff,
cross-platform deterministic rollback.

**Carried from PHYS-13b** (`reviews/phys13b-ruling.md`): `bench_debris_20k`'s row, missed and accepted for that package (15 ms at best on 14 cores,
against 3.0 and at most 4.5). Open, for Ollie: are the 20,000 meant for the CPU's step, or for GPU debris with a smaller row for the CPU?

**Spec.** Evolution path v3.

### PHYS-15 Move the `physics_*` agent surface into `euc_physics`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `physics_*` tools live in `euc_engine_mcp/src/physics.rs` today. Move them into `euc_physics`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_physics --features tools`; `cargo test -p euc_engine_mcp --test physics`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A4, with the Done when line added; record `reviews/done-sweep/PHYS-15.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### PHYS-21 Depenetration resolves static contacts last

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** A character controller never ends a step inside static geometry when a position
outside it exists. `Ctx::depenetrate` takes the first contact under its threshold, at most four
times, with no priority. Pressed between a character and a wall it goes back and forth between
them and can end on the push out of the character, about 1 cm inside the wall. Its next step's
push out of the wall has no character push beside it, so anti-cheat's movement check reads it
as the pawn's own speed under any crediting rule (ACHT-12's second variant, a 4.25 m/s finding
against 4.2 in a pawn pressed into a wall at a slant). The pose is also what lag compensation
rewinds, replays record and a predicting client computes. Filed by ACHT-12's plan review
addendum (`reviews/acht12-plan-review.md`, A2), on the P3b → P4 gate; ACHT-12 may merge first.

**Scope.**
- **Phase 1** as today: any contact, the first under the threshold, up to 4 iterations, within
  the budget `radius + 2·skin`. Movers stay in phase 1 and keep stamping a discontinuity.
- **Phase 2**, static contacts only (`PushSource::Static`), run only when phase 1 made a
  non-static push or ran out of iterations with a contact still under the threshold, so an open
  field costs no extra query. Each iteration pushes out of the deepest static contact (ties by
  collider id), at most 4, stopping when none is under the threshold. Its budget is what phase
  1 left plus the length of phase 1's character and mover pushes.
- Statics are hard and characters soft: in a pinch the capsule ends outside the wall within
  tolerance, still overlapping the character. A true static pinch ends at a deterministic
  position with no NaN. Fixed iteration counts and the same f32 operations as today.
- ACHT-12's `character_push` rule is unchanged.

**Tests.** A pawn pushed into a wall by a character ends with static penetration within
tolerance, and its next step reports no static push (ACHT-12's second variant: three pawns
walking beside a fourth along a wall, each turned 0.3, 0.45 or 0.6 rad towards it). A wall thinner than the radius is never tunnelled. A narrow static
pinch is bounded and deterministic. An open field makes no extra contact query (counted in a
test build). Colliders added in the other order give the same end position. ACHT-11's and
ACHT-12's cases pass. Mutations: phase 2 removed; the first contact instead of the deepest;
phase 2's budget unbounded; phase 2 on every step (the query count).

**Cost.** `bench_move_and_slide` cases for an open field and a pinch; the soak's server tick
p99 before and after. An open field unchanged within noise; a pinch at most 4 extra static
contact queries a move. A server-tick budget row that moves is reported, not re-baselined.

**Pins.** A `test-faults` feature on `euc_physics`, from `[dev-dependencies]` only, with
`faults::set_static_last_off(true)` restoring today's loop bit for bit, kept as a test against
the old values. Class A must not move: physics pins with no pinch against a static body (open
field, steps, slopes, ground snap), transport pins, replication pins without pawns in contact,
the wire, schema and handshake hashes, and the determinism double run. Class B is approved in
advance under that proof (A2): the soak report's positions and digests, the replay golden and
state hashes under `goldens/`, prediction and `euc_gameplay_net` pins with pawns in contact
near walls, and pinch tests, each listed old and new. No wire-revision bump; the physics spec
says a mixed client and server build sees corrections in pinches.

**Done when.** `cargo test -p euc_physics -p euc_gameplay -p euc_gameplay_net -p
euc_anticheat`; the 10-minute 16-client net soak with 0 `Review` on seeds 1, 2 and 3;
`cargo run -p xtask -- ci`.

**Built.** `depenetrate` in `character.rs` runs a second pass over static contacts only
(`PushSource::Static`), deepest first with ties by collider handle, at most four times, when the
first pass pushed out of a character or mover or used all four iterations. Its budget is what
the first pass left plus the length of the first pass's character and mover pushes. ACHT-12's
rule sees both passes' static pushes, one by one: with PHYS-22, the rule as merged credited a
wall's pop out of its skin and the soaks gave one movement finding a seed, so it is taken per
static contact in the same PR (ACHT-12's Built note). `faults::set_static_last_off` (feature
`test-faults`, dev-dependencies only) restores the single pass, and `faults::contact_queries`
counts contact queries. Tests: 576 pinches (one character every 15°, four overlaps, a wall on
the pusher's line and 0.3 and 0.6 off it, touching and 2 cm in) all end within 1 mm outside the
wall, where 432 ended inside before, up to 27 cm; the step after a pinch, the pusher gone, moves
the capsule less than 1 mm; a 10 cm wall is not tunnelled at 30 cm overlap; a narrow static
pinch is finite, within two budgets and the same whichever order its colliders were added in
(with equally deep walls the tie goes by collider handle); pinches end bit for bit in the same
place in either order; an open field makes exactly the queries it made before, a pinch at most
four more. ACHT-12's pinch tests now assert the push reported is a part of what moved (the wall's
pop out to the skin is the rest) and keep their old assertions under the switches. The second
variant's gameplay scene (three pawns turned 0.3, 0.45 and 0.6 rad into a fourth on a wall) gives
no movement excess with or without PHYS-21 once PHYS-22's pushes are right, so its test is the
physics one above. Pins it moved: listed with old and new values and attribution in the PR and in
`ci-logs/phys21-22-pins.md`.

**Done when is not met on the soaks: C9's 0 `Review` is amended for this PR only** (ruling,
2026-11-15). The 10-minute 16-client soaks with PHYS-21, PHYS-22 and ACHT-12's per-wall rule
give seed 3 no `Review` (its tick-5273 finding is gone) and seeds 1 and 2 one movement
`Review` each, exactly the two traced: tick 32234 at 2.1806 m/s and tick 13721 at 2.1513 m/s
against 2.1, with 0 `Restrict` on all three. Neither involves a depenetration push beside the
move, and ACHT-12's merged rule gives the same two. Both are PHYS-25: a glancing move ends
inside a wall's skin, and its pop back out adds to the move when the pawn turns away; main has
it too (`ci-logs/phys21-22-soak-review-2.md`, `ci-logs/phys25-glance-on-main.log`). PHYS-25 is
now on the P3b → P4 gate and `gate.net_soak` stays red until it lands.

**Merged without squashing** (C8 of `reviews/phys22-plan-review.md`, F7 of
`reviews/phys21-22-pr437-review.md`): PHYS-22, PHYS-21 and ACHT-12's per-wall rule are separate
commits, each building on its own (`ci-logs/phys21-22-commits-check.log`), so either change can
be reverted alone.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the PHYS-21 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-22 Capsule-capsule push normals at oblique offsets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | — | done |

**Goal.** A character's push out of another character points along their horizontal centre
offset. ACHT-12's build found that two upright capsules at an offset that is neither along an
axis nor at 45° give a rotated push: a pusher at (−0.22, 0, 0.976) from the pawn pushes along
about (−0.976, −0.22). The reproduction (`ci-logs/phys22-repro.txt`) found the cause in parry
alone: two level capsules, not oblique ones, go through GJK and EPA on a flat Minkowski core. A
capsule yawed about its axis is exact only because rounding breaks the tie. Anti-cheat credits that push, lag compensation rewinds the pose it leaves
and replays record it. Filed by ACHT-12 PR A's review (`reviews/acht12-pr433-review.md`, F1),
on the P3b → P4 gate beside PHYS-21; it lands before or with PHYS-21.

**Scope.**
- **Reproduce outside our code first.** Call `parry3d::query::contact` directly on two upright
  capsules (the shrunken inner capsule and a character capsule, with the same prediction
  margin) at the reported offset and across a sweep of angles.
- If parry alone gives the rotated normal, report it upstream and compute character-versus-
  character contact in closed form: closest points of the two vertical segments plus the radii,
  with the normal along the horizontal centre offset when the segments overlap in height. Parry
  stays for every other shape pair.
- If parry gives the right normal, the defect is in our query path (`contacts_local`) or in the
  test fixture's poses: fix it there.
- A plan goes to review before any contact code of our own is written.

**Tests.** Oblique-offset pushes at 5° steps point along the centre offset within tolerance.
ACHT-12's pinch scene and its abuse cases with oblique pushers (the variants its fixtures mark as
axis-aligned until this WP) pass.

**Pins.** Pinch positions and Class B pins move once, together with PHYS-21's, under PHYS-21's
`test-faults` proof extended to this change. Class A as in PHYS-21.

**Done when.** `cargo test -p euc_physics -p euc_gameplay -p euc_gameplay_net -p
euc_anticheat`; `cargo run -p xtask -- ci`.

**Built.** `capsule_pair.rs` measures two capsules from their segments with parry's
`closest_points_segment_segment_with_locations_nD`; `SceneQuery`'s `contacts_local` and
`sweep_local` call it through `contact_pair` and `cast_pair` in `query.rs` for any two
capsules, at any tilt (no uprightness test). A sweep of two parallel capsules is a ray against
the capsule that is their Minkowski difference (radii plus the target distance); a start within
the target distance stops at once unless it moves away and penetrations are not stops, as
parry. Non-parallel pairs and every other shape stay on parry. Stacked segments push along `+X`
for the query when its own body (the filter's first excluded body) has the lower handle, `-X`
otherwise. `faults::set_capsule_pair_off` (feature `test-faults`, dev-dependencies only)
restores parry's general path. Tests: closed-form agreement for upright capsules over 5,000
seeded cases (level ones included) within 1e-5 m and 0.26°; a parry canary at 77°, 13° and
283°; pushes at 5° steps along the centre offset; yawed pushers at 0, 0.52, π/2, π and −2.2
rad; tilted capsules; stacked pairs both ways and through `move_and_slide`; sweeps at 5° steps
and four side offsets within 0.1 mm; ACHT-12's pinch at every 5° and its slanted-wall case
from five sides; anti-cheat abuse cases with pushers 25° and 60° off the axes; a hashed sweep
pinned in debug and release. Measured (`ci-logs/phys22-measure.md`): capsule against a level
cylinder (PHYS-23) and against a tall box or hull at a near touch (PHYS-24) are wrong too; rays
against capsules, triangles, meshes, cuboid floors and scaled hulls are exact. No existing pin
moved: the workspace's tests pass unchanged. Evidence for the PR: `ci-logs/phys21-22-*`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/wp-done-and-netc31-ruling.md` Addendum 1, F3, and `reviews/done-sweep/layer0-ruling.md`, question 1, the PHYS-22 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-23 Capsule against a level upright cylinder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-22 | done |

**Goal.** A capsule's contact with an upright cylinder of the same height, level with it, is
exact. parry's general path (GJK then EPA) gives 152 of 360 cases wrong, up to 90° off
(`ci-logs/phys22-measure.md`); a cylinder 0.5 m taller is exact, and a yawed one is exact only
because rounding breaks the tie. No soak scene, gameplay crate or starter has such a cylinder,
so it is off the P3b → P4 gate. Filed by PHYS-22's measurements (C5 of
`reviews/phys22-plan-review.md`). PHYS-24's core-segment query covers it and closes it there
(C6 of `reviews/phys24-plan-review.md`).

**Built (by PHYS-24).** The capsule's core segment against the cylinder is exact on every row
of `phys22-measure.md`'s cylinder set (`ci-logs/phys24-core-measure.md`). A level cylinder
whose axis lies inside the capsule is not exact on either path and is PHYS-26.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_physics --lib the_level_cylinder_is_exact_on_the_core`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5 (built by PHYS-24; `ci-logs/phys24-core-measure.md`:9 and :10), with the Done when line added; record `reviews/done-sweep/PHYS-23.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### PHYS-24 Capsule against a box or hull wall at a near touch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-22 | done |

**Goal.** A capsule touching a flat static face within a few millimetres gets the face's normal
and its true depth. parry's general path gives 14 of 1,080 cases against a tall cuboid and 68 of
1,080 against a convex-hull box wrong at 0.1 to 5 mm deep, up to 90° off (a `+Y` normal, a 4 cm
push upwards) with a distance near 0; a wall whose edges sit at the capsule's segment ends is
exact, and a yawed capsule only because rounding breaks the tie. A pawn walking along a wall is
in exactly that state. On the P3b → P4 gate. Filed by PHYS-22's measurements; plan ruled in
`reviews/phys24-plan-review.md` (its own PR, after PHYS-21 and PHYS-22).

**Scope.** The query capsule's core segment is queried with the prediction plus its radius
through parry's normal dispatch, and the radius taken off: GJK distance on the core is not
degenerate until the depth passes the radius. Capsule pairs keep PHYS-22's segment helper; a
ball query stays on parry. Every contact and sweep row exact
(`ci-logs/phys24-core-measure.md`). Conditions C1 to C12 of the ruling. Its attribution of
final-check zeroings is an A/B soak, seeds 1 and 3 on its head with `EUC_PHYSICS_BEFORE=phys24`
on and off (ruling 7 of `reviews/phys24-pr443-review.md`, superseding this scope's earlier
replay of the 51 traced and 2 PR A zeroings and that line of Addendum 1 §7: the traces hold
recorded normals, not geometry, so no contact-query change can move them).
`TRACED_ZEROINGS` and `PR_A_SOAK_ZEROINGS` in `character.rs` stay as the credit rule's
fixed-input regression tests; no PR has to change them.

**Built (PR 1; plan ruled with Addenda 1 to 3, the composite rebase split to PHYS-29).**
- The core query (C1 to C6): a character capsule against anything but a capsule is queried on
  its core segment with the prediction plus its radius, and the radius taken off; below 1 cm
  from the core a box or hull hands over to the whole capsule. Every C5 contact row is exact
  (`every_measured_wall_row_is_exact_on_the_core` and the tests beside it in `query.rs`);
  sweeps and casts are unchanged and not exact, measured as canaries (`cast_by_size_table`,
  `ci-logs/phys24-c5-*.log`). PHYS-23's level cylinder is closed by it; a level
  cylinder whose axis lies inside the capsule is PHYS-26. C7 (the cast rows) is withdrawn by
  Addendum 1: casts are measured as a canary (`cast_by_size_table`), and the controller makes
  no shape cast after PHYS-25 PR B (T7).
- Size (Addenda 2 and 3, T1, T2, T5, T6, T8): every cuboid is clipped to the box near the
  segment, loosened by the radius, the prediction and `M_DEEP` (1 m), with the real faces
  exact, widened deep inside a box to the nearest real face; every hull is queried in its
  own frame built in `f64` with the rotation normalised (`local_frame.rs`), and a compound's
  parts one by one, culled by their bounds, the nearest reported with its part index. A round
  cuboid or round hull goes through its inner shape with the border added to the radius
  (parry's segment query against the round shape gave no contact 1e-4 m from it, found by
  `within_the_handover_the_push_is_along_the_face` at the fix head). Boxes
  from 0.5 m to 5 km are within 2.1e-7 m and hulls at the 10 m cap within 2.6e-6 m, graded
  against an independent reference rotation (`ci-logs/phys24-cuboid-clip.md`). Hulls over
  10 m of half-extent are refused at cook, by `ShapeRef::validate` and at `attach_collider`,
  compound parts included, with the same message (registration's naming the entity and body);
  this PR's own C8 wall was the only one, now at the cap; main had none. Cuboids are never
  capped. A cook cache from before this PR can still serve an over-cap hull, as the cook
  fingerprint is unchanged (bumping it would move the cook goldens); registration refuses it
  at load. A hull or composite whose farthest bounds corner is past 35 m from its origin draws
  a load warning and is counted (`far_composites`); the interim limits are in the spec's
  Resolution.
- Entry points (C8): projectile sweeps and overlaps unchanged and measured
  (`ci-logs/phys24-entry-points.md`); filed as PHYS-27 and PHYS-28.
- A thin trimesh wall can still be pushed through from a deep overlap, as before; the core
  query does not change it.
- Pins: the core-results hash (moved again at the review's fix head by F1, F2 and the round
  shapes' inner-shape route, and now hashing both normals and both witness points), the new
  local-frame hash and the new trimesh core hash (each the same in debug and release) and
  the wedge pinch (5.4e-7 m in x and 3.0e-6 m in z from the core query, then 2.2e-8 and
  7.5e-8 m from the clip, each kept under its switch). No other pin in the workspace moved.
  (Superseded by PHYS-29's matrix:) Expected to move in PHYS-29: only the trimesh core hash, under `rebase` (and under `triclip`
  if T4's triangle clip lands), and under `handover` only the hashes D13 lists in advance; with
  `rebase` and `triclip` on, the core-results hash, the local-frame hash, the wedge pin and
  Class A do not move. Any other pin that moves goes to the reviewer.
  Corrected by PHYS-29 (`ci-logs/phys29-pin-matrix.log`): the pins that move in PHYS-29 are
  the trimesh core hash, and under `hullshift` the core-results and local-frame hashes; the
  wedge pinch and Class A do not move.
- Mutations (`ci-logs/phys24-pr1-fix-mutations.log`): 33 of 34 on `43c53e50`; the miss,
  `core_contact`'s own handover, was closed by adding a trimesh wall to the core-results hash
  in `e14a054c`, where both handover rows were rerun and caught by the hashes only; the other
  32 rows' code is unchanged between the two. At the final head, with the trimesh in its own
  hash (G5) and the round shapes' witnesses tested (G1), all 34 were rerun in one run and all
  are caught (`e85364e4`; the earlier log is kept as `phys24-pr1-fix-mutations.43c53e50.log`).
  The rows: C10's nine on the core query, the
  thirteen on the clip, the hull frame, the `f32` frame change and the refusal sites, and the
  review's (the quaternion not normalised, the adaptive cut removed or on the wrong end, the
  compound loop removed, its tie order reversed, its cull too tight, its part index dropped,
  the round shapes' inner-shape route and its witness moves, the clipped path's handover). The
  two handovers, `M_DEEP` and the radius in the margin are caught only by the hashes and the
  wedge pin: both sides of each are exact on every measured row, so they are equivalent at the
  bars (the delta review). Removing the handover was PHYS-29's D13, withdrawn: composites take D28's rule (PHYS-29), single shapes PHYS-30.
- Cost, on a quiet host: the clip and frame change add 9% to 62% (0.03 to 0.15 µs) per call
  over the unclipped core query on a single shape, still cheaper than main's whole-capsule
  query (the 1 km box least, 0.85× from the top and 0.99× from the side); a compound of 64 hulls
  seen from the side, its bounds meeting many parts, is 1.12× main's query and 0.84× the
  unclipped core's. `move_and_slide` is below main's in every scene
  (`ci-logs/phys24-cuboid-clip.md`).
- Soaks on the fix head (10 minutes, 16 clients, seeds 1 to 3,
  `ci-logs/phys24-fix-soak-seed*.txt`): 0 `Review` and 0 `Restrict` on every seed, 0
  final-check zeroings (with PHYS-24 switched off on this head: seed 1 has 4, two of them PR
  A's cases, seed 3 has 2, one case printed twice, and seed 2 was not run), no movement
  finding on any axis (horizontal, up or down, at any severity), visible snaps 0, pushes over
  ACHT-11's cap 0, server tick p99 1.43 to 1.46 ms. The yard's largest collider is a 30 m
  half-extent cuboid; no shape was refused or warned about. Each seed still fails only
  `unfired_shots` (NETC-25).
- Attribution (ruling 7), the same head with `EUC_PHYSICS_BEFORE=phys24`
  (`ci-logs/phys24-fix-ab-before-phys24-seed{1,3}.txt`): seed 1 has 4 final-check zeroings and
  one horizontal movement `Review` at tick 32234 (2.1806 m/s, limit 2.1), PR A's own; seed 3
  has 2 zeroing lines (one case printed twice) and no `Review`. The zeroing lines print no tick
  or client; PR B's must (ruling 7). With PHYS-24 on, both are 0. This attributes them to the
  contact query; it does not show PHYS-25's mechanism is fixed, which PR B still owns. The 3
  and the 2 zeroings kept in `character.rs` are the credit rule's fixed-input regression
  tests, not PHYS-24 evidence.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/wp-done-and-netc31-ruling.md` Addendum 1, F2 and F5, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-25 A move ends outside the skin of what it slid past

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-21, PHYS-24, PHYS-29, PHYS-32 | done |

**Goal.** A character's move never ends inside the skin of a static body it did not hit.
`move_and_slide` casts each move its length plus one skin and backs off `skin / -dir·n` from a
hit. A glancing move, nearly along a wall, can reach no hit within that cast and still end
closer to the wall than the skin, because the backoff it would have needed is longer than the
extra skin the cast looked ahead. In PHYS-21/22's soak, seed 3, tick 5272, a crouched pawn
pressed along a wall by another started the move 2.0 cm from the wall (its inner capsule's
contact at the threshold), moved 1.18 cm towards it along a direction 20.7° off the wall, the
cast of 5.33 cm reaching only 1.89 cm across, and ended 0.82 cm from the wall
(`ci-logs/phys21-22-soak-review.md`, from instrumentation). The next step's depenetration pops
it 1.2 cm back out: the controller jitters against walls, and with no character push beside
it the pop is the pawn's own motion, at most a skin a tick. **On the P3b → P4 gate**
(ruling on PHYS-21/22's soaks, 2026-11-15): with PHYS-21/22 in, the 10-minute soaks' seeds 1
and 2 each keep one movement `Review` from this alone (tick 32234, 2.1806 m/s; tick 13721,
2.1513 m/s; limit 2.1), with no depenetration beside the move. A crouched pawn slides along a
wall 10° to 14° into it; each move ends 5.7 to 8.7 mm inside the skin and is popped back out
the next step; when the wish turns away from the wall, the pop and the move add
(`ci-logs/phys21-22-soak-review-2.md`). Main has it too: a focused scratch case on main
adc4e15a, a crouched walk 20° into a wall that then turns away, ends 11.7 mm inside the skin
and reads 2.130 m/s, one `Review` (`ci-logs/phys25-glance-on-main.log`). `gate.net_soak` stays
red until it lands. Its done criterion includes the movement `Review` row of `gate.net_soak_udp` (the soak
over real UDP, MCP-23), which carried `known_red: "PHYS-25"` until PR B took it off. Filed by the
2026-11-15 addendum of `reviews/acht12-plan-review.md` (B3). PHYS-24 does not fix it: it
changes the query's shape, not the controller's backoff.

**Scope.** A move's end respects the skin: for example, check the end pose against statics
within `skin` and stop short along the move, or cast far enough to cover the backoff. Same f32
operations on every platform; an open field makes no extra query.

**Pins.** Class B under PHYS-21's proof, with its own `test-faults` switch: pins with a
character sliding along a wall move. Class A as in PHYS-21. PR B's pins and their classes follow R87 of
`reviews/phys25-prb-measurement-plan-review.md`: old, new and attribution in
`ci-logs/phys25-prb-pins.md`, every old value restored under `EUC_PHYSICS_BEFORE=phys25`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22, recording what `reviews/phys25-prb-measurement-plan-review.md` Addenda 17 to 22 accepted). `cargo run -p xtask -- ci`, its determinism double run included. The mover's rows and grader find 0 under thr, and every gate stop is classed (`gate-differences-2ccb6e7d.md`). `phys25_cost` and the shipped `mover-cost` meet R84, with the valve uses and the named exceptions listed below and carried by PHYS-39. R148(8)'s 10-minute soaks (loopback seeds 1 to 3 and UDP seed 1, both arms) pass, with 0 movement Reviews with the mover and R149's 80% test. Loopback seed 1 is equal at the final mover code.

**Plan ruled** (`reviews/phys25-plan-review.md`, GO with conditions C1 to C14): two PRs, each
squash-merged. PR A, the credit rule's final check (C6), first; PR B, the controller casting
to `skin − τ` (C1 to C5), with the gate soaks. PR B depends on PHYS-29, and by PHYS-24's Addendum 3
(T7) makes no shape cast in the controller. On PR B's head the gate's zeroing evidence is every
final-check zeroing printed with tick and client, none within the validator window of a
`Review`, plus the same A/B soak under `EUC_PHYSICS_BEFORE=phys25` (ruling 7 of
`reviews/phys24-pr443-review.md`); PHYS-24's 0 `Review` does not stand in for PR B's own
attribution of the two `Review`s at ticks 32234 and 13721. PR B's merge requires K1, H12 and J8 of
`reviews/phys32-pr480-review.md` (ruled into R51 of
`reviews/phys25-prb-measurement-plan-review.md`).

**Built (PR A, the credit rule, C6).** The final check covers only steep opposing contacts
(`StaticPush::steep`, set by `depenetrate` from the controller's walkable test), with tolerance
`1e-6 + Σ_{walkable} b + 1e-3·|r|`; the pass and the upright part are unchanged, and so is
every position. `faults::set_face_noise_off` (`EUC_PHYSICS_BEFORE=facenoise`) restores the tilt
allowance.

Why contacts on what the trace shows as one face differ by that much is unconfirmed;
capsule-against-box normals near an edge (PHYS-24) are the suspect. Tests in `character.rs`:
- PR #437's 51 traced zeroings replayed: 48 credited, and the 3 whose wall contacts are 1.2e-3
  to 1.2e-2 rad apart stay zeroed, conservatively, with the tolerance not widened. The tilt
  rule zeroes 32 of the 51 on the printed 5-decimal values (all 51 at full precision in the
  soak).
- Two more zeroings from PR A's own soaks (seed 1's second and third, 1.7e-3 and 4.9e-3 rad
  apart): both stay zeroed.
- 1°, 10° and 30° ramps beside an oblique wall with the slide downhill: credited (zeroed under
  `facenoise`).
- 49.9° and 50.1° at the walkable limit.
- A walkable 49.9° ramp in a narrow steep corner, the bound on both sides: zeroed when the
  excess out of the wall is beyond the ramp's push across, credited within it.
- A 20,000-case jittered sweep (floor normals and 2 to 4 contacts per face jittered by up to
  1e-4) with no zeroing.
- A 30° ramp's step out of a wall within the walkable sum.
- `depenetrate` marking a push steep by the move's own walkable limit.

Mutations: walkable contacts checked again, the walkable sum or the angular term dropped, and
steep decided by another threshold, each caught (`ci-logs/phys25a-mutations.log`).

**Seam crossing (PHYS-29's D26).** Between separate colliders the query is exact: in the core
regime every per-collider contact is exact for its collider. At a coplanar seam the
neighbour's edge contact is never more binding than the face contact, but a per-contact
velocity plane sees a ghost slope of at most acos((r + g)/(r + s)) toward the seam (about
13.9° at s = 1 cm and 19.4° at 2 cm for r = 0.33, g = 0). That is PR B's to handle, as the
consumer of contacts. PR B's pre-code measurement adds a seam crossing: cuboid and hull pairs
and lane D's floor seam at z = −3, 24 yaws at walk and run speed, per-collider contacts at gaps
from skin − τ to skin + prediction with their tilt against the bound, the horizontal speed
lost, the vertical displacement, the pushes reported to the credit rule, and a spawn 5 cm into
a seam. Suggested bars, for the reviewer to set: no vertical displacement over 1e-4 m, no speed
loss over 1%, no push credited, no `Review` in the scripted crossing. The yard soak cannot
exercise a seam, so the scripted lane D crossing joins PR B's gate evidence. PR B picks a remedy
only after that measurement, with one function for client and server.

**Poses inside a solid (PHYS-29's M3, Amendment 4).** PHYS-29's M3 found one step-up shape cast
in yard seed 3 starting with its core 4 cm inside a single cuboid
(`ci-logs/phys29-m3-band-entries.log`). PR B's measurement shows that no step-up, probe or move
evaluation is accepted from a pose whose core is inside a solid, with a counter that is 0 on
the three seeds, and reports how often a hypothetical probe pose is inside one, or has its core
below a trimesh or height-field sheet. Every line it prints carries the tick and the client.
Spawns and teleports place a pawn by a downward probe and never rely on depenetrating through a
sheet (PHYS-29's D17 and Amendment 5). Nothing may key on a height field's contact `subshape2`:
it is the triangle at and above `CORE_EXACT_GAP` and 0 below it (#466's F4).

**The soak's head-on pairs (VER-05, #508; R131 to R140 of
`reviews/phys25-prb-measurement-plan-review.md`).** With the head-on pairs the loopback soak's
seed 3 raises one movement `Review`: tick 17385, client 2, 2.100404 m/s against 2.1. It is this
WP's wall pop. The client crouches along a steep wall, three moves in a row end inside its skin,
and at 17385 the wish turns away, so the 0.0067 m pop adds to the move. No pawn pushed it
(`ci-logs/phys25-prb/r125-loopback-seed3-246107c3-diag.log`). The gate runs seed 1 only, which
passes, so the gate carries no tag. The UDP soak's traced rerun raises one `Review` of the same class:
tick 10111, client 9, 2.100404 m/s. The client crouches along a steep wall (normal +z), the moves
from 10102 to 10110 end inside its skin, and the 0.0116 m pop adds when the wish turns away; again
no pawn push and real inputs (`r125-udp-9a647747-diag.log`). The first UDP run's tick 7816 Review,
2.2312 m/s, was not traced (`r120-udp-new-00cd3772.log`). PR B's done-when gains an A/B on
loopback seed 3: tick 17385 clean with the mover and present bit for bit under `phys25`. It also
gains the class of every UDP movement `Review`, traced with the soak's review window. PR B also makes `MoveResult` and
`CharacterMovement` report, read-only, the depenetration's static pushes with their steep flags and
the raw character push (`MoveResult::raw_character_push`, `static_push` and `steep_static_push`,
summed per step in `CharacterMovement`'s `raw_pushed_out`, `static_pushed_out` and
`steep_pushed_out`). With those, a wall pop can be told from a pawn pressing the client into a
wall without a diagnostic (R140). `phys25_pawns.rs`'s
`the_move_report_tells_a_wall_pop_from_a_pawn_press` pins the report bit for bit (R143). If PR B slips, that report becomes its own PHYS WP. The UDP
gate's `known_red` label for movement `Review`s came off with PR B (2317d7c1).

**Built (PR B, review).** The mover, as the statement in the module spec ("The character
mover") and `reviews/phys25-prb-mover-statement.md` give it, with the rulings of
`reviews/phys25-prb-measurement-plan-review.md` to Addendum 21. Evidence is in
`ci-logs/phys25-prb/`:
- **Rows and grader.** All 17 rows pass, and the debug-on run passes (50 tests).
- **Pins.** The R87 run passes with no pin moved (`ci-logs/phys25-prb-pins.md` §3c).
- **Mutations.** `mutations-3da60dc7.md`: every mutant is caught except 6, 8, 27 and 30, each
  argued in writing. Mutant 30's equivalence argument rests on the ρ(P) bound, for the PR review.
- **The proven shortcut (Addendum 19).** At the skin and approaching, a part stops the move
  at t = 0 only when an upper bound proves the path reaches skin − τ within the step. It is
  bit-identical to the build without it (mutant 40), and it keeps the open field at 3 part-queries.
- **The I1 screen (R162, R163).** ρ(n_p, P) did not bound a line's shift when the axes' ulps
  differ, so I1 could break by up to about 4e-5 m at x and z near 1,000 m. Each line now moves to
  P by its own u·(P − E), less SLOPE_PAD·|P − E| and a derived ε of 1e-9 (41a3936a).
  - Tests: a predicate test, a 100,000-case property test (0 bad accepts; the old screen makes
    896), and mutants 3, 42, 43 and 44, each caught.
  - The grader measures every screened part at P.
  - Outputs are equal in every row and in the loopback soak; only cost counters moved
    (`screen-differences-c1780e09.md`).
- **Lever 3** (R84's third lever) is out of PR B, as ruled; its trace is `lever3-trace-d5b092c6.log`.
- **Soaks** at 0bed9799, both arms:
  - Loopback seeds 1 to 3 pass with the mover. Under `phys25`, seed 3 keeps tick 17385's
    `Review` bit for bit, and with the mover it is clean.
  - R149's test passes. The mover's push episodes are 82%, 87% and 80% of phys25's, and its
    contact ticks 91%, 104% and 96%. The mover's steep pops are all pressed (0 unpressed over
    1 mm), against 1,635 to 2,612 unpressed in phys25.
  - Correction p99 is 0.484, 0.463 and 0.489 m against 0.421, 0.435 and 0.400 m, which does not
    rise over 10% on all three seeds.
  - UDP seed 1 passes in both arms, with server tick p99 2.7 ms. An earlier UDP run that hit a
    181 ms host stall is kept as `-run1-host-stall`.
- **R168's gate (Addendum 21).** Approaching, with `reaches`, a part also stops at t = 0 when
  every t up to where an upper bound reaches the skin assigns the start's pose. The bound uses
  PHYS-32's `witness_rel`, a point of the part relative to the capsule's centre, so it carries no
  pose-sized pad (9f9d99c4). Every gate stop is classed in the rows against detection without
  it (`gate-differences-2ccb6e7d.md`): 0 at another pose or on a clear part in every row, the
  rest the same stop or (γ) the same pose at another t, and 4 of R26's 100,000 paths (class ε,
  accepted by Addendum 22) where detection without the gate ends a proven prefix; with a raised
  budget it places at s0, checked in every row and by a unit test on the four. The loopback soak's outputs are equal.
  Mutant 45 (a fixed 6e-5) fails rows A, Q9 controller and R26; mutant 46 turns it off. It takes
  the crowd of 16's capsule queries from 9.53 to 7.02 per pawn-tick at 0 m and from 11.51 to
  8.45 at 1,000 m.
- **Cost (R84, R164, R170)** at 9f9d99c4, at load under 1 (R167): `bench-cost-9f9d99c4.log`
  (paired, the per-class trace and each run's ratio range) and `bench-shipped-9f9d99c4.log`
  (the shipped `mover-cost`, which checks `euc_physics::TEST_FAULTS`). There are 0 warm
  allocations in every scene. As multiples of today's (mean, p99, replay):
  - **Valve uses (R170(1)), cause: capsule neighbours pressing at the skin go to `bound_part`
    (no face lines):** the crowd of 16 at 0 m (2.79, 2.28, 1.82), the crowd of 150 at 0 m p99
    (1.72, 2.10, 1.59), and the mean and p99 of the crowds at 1,000 m (16: 2.71, 2.25; 150:
    2.10, 2.28).
  - **Named exceptions (R170(2), Addendum 22 (b)), each removed by PHYS-39:** replay of the
    crowd of 16 at 1,000 m (2.56×) and of the crowd of 150 at 1,000 m (3.01×), capsule
    neighbours; stairs at 1,000 m p99 3.78× and replay 3.91× (mean 2.53×). The stairs' trace by
    step and phase (`ci-logs/phys25-prb/stairs-trace-e8b846aa.log`) puts the extra 1.9 queries a pawn-tick in the
    bounded queries and placements of the move and the three vertical probes (0.24 each), none
    at 0 m: the start is off the skin by the riser axis's `f32` resolution, so the gate's pose
    condition fails on the probes' descent and detection bounds and places.
  - **Reported (R169):** the all-axes crowd (3.4 to 3.6× mean) and the 1,088 m rows.
  - **The wall at 0 m** is met (Addendum 22 (c)): today's controller ran 11.06 µs on that host
    against 6.1 to 6.5 µs before. Absolute bars are judged only when that control row is within
    15% of its reference.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-a.md` A1, with the network-lead sign-off (delegated) for `euc_anticheat/src/motion.rs` (doc comments only); the Done when line added from `reviews/phys25-prb-measurement-plan-review.md` Addenda 17 to 22; the named exceptions are carried by PHYS-39; record `reviews/done-sweep/PHYS-25.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### PHYS-26 Capsule against a level cylinder whose axis lies inside it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-24 | done |

**Goal.** A capsule overlapping a level upright cylinder past the capsule's radius, with the
cylinder's axis inside the capsule's core, is pushed out the shorter way. PHYS-24 measured both
query paths at 72 headings (5° steps). It counted a push as wrong when it is more than 5° off
the shorter way out, along the line between the two axes:

| Axis separation | PHYS-24 core path, wrong of 72 | parry's general path, wrong of 72 |
|---|---|---|
| 0.35 m | 45 | 14 |
| 0.5 m | 15 | 9 |
| 0.8 m | 17 | 11 |

The core path is exact at shallow depths, where the general path is 90° off. Past the radius
both are wrong, and PHYS-24 keeps the cylinder on the core with no second handover, as ruled at
its review. `a_level_cylinder_with_the_segment_inside_is_pinned_as_it_is` in `query.rs` pins
the core's counts, so a change that moves them fails there. A ball is exact on both paths.

**Where a cylinder can come from.** The cooker never emits one: `CookedShape` is only a convex
hull, a compound of hulls, a triangle mesh or a height field. In this repository only
`euc_physics` and its tests build `ShapeRef::Cylinder`, and no `.ron` content names one. But
`ShapeRef` deserialises with serde, so a game's own code or data can place a cylinder.

**Security note.** A cylinder is static, so its push is never credited by anti-cheat. The
credit stays within `|r_h| ≤ |c_h|`, the pawn push that ACHT-11 caps. A wrong-way normal can at
most fail to cancel credit for a push into the cylinder, and can never add credit. On a steep
contact it can zero credit, which is conservative. The wrong-way pop is judged as the pawn's
own motion, so the risk is a false Review, never credit. The reviewer reads this note at
PHYS-24's PR review.

**Built.** `core_contact` takes a closed form when the capsule overlaps a cylinder
whose axis is parallel to its segment (within 1e-6 of the cosine): their Minkowski difference
is the cylinder, lengthened by the segment's half-length and grown by the capsule's radius, so
inside the lengthened cylinder the push is sideways (along the line between the two axes) or
along the axis, whichever is shallower, and in the rounded rim it is from the nearest point of
the lengthened cylinder. It is exact at any overlap, so it runs whenever the segment is within
the radius (`c.dist < r`), not only past it: measured, the segment query was also off in some
yaws between 0 and the radius. On the axis itself it pushes along the cylinder's own +X. A tilted
cylinder and every other shape are unchanged. `a_level_cylinder_with_the_segment_inside_pushes_the_shorter_way`
(the pin renamed and moved) now counts 0 wrong of 72 on the core at 0.35, 0.5 and 0.8 m, with
parry's general path still 14, 9 and 11; `a_parallel_cylinder_is_exact_through_its_side_top_and_rim`
checks seven offsets through the side, top, bottom, rim and axis by hand within 1e-5 m and
0.01°, under 12 yaws and a 0.3 rad tilt of both. The core hash moved (the seeded set has a
cylinder); the `test-faults` switch `set_parallel_cylinder_off` (`EUC_PHYSICS_BEFORE=phys26`,
also implied by `phys24`) gives the PHYS-30 hash back. The security note above is unchanged in
direction: the push now points the shorter way, so a wrong-way pop no longer happens. Still open:
- Physics review of the closed form (delegated, 2026-12-08): approved, `reviews/done-sweep/batch42-ruling-b.md` PHYS-26; the parallel test accepts about 1.4 mrad.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` PHYS-26, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/PHYS-26.md`.

### PHYS-27 A projectile's hit on a large surface is exact

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-24 | done |

**Goal.** `SceneQuery::sweep_projectile` reports a ball's hit where the ball touches the
surface, to 0.1 mm along the normal and 0.1°. Today it is parry's shape cast of a ball
(`cast_pair`), which PHYS-24 does not change. PHYS-24's C8 rows
(`ci-logs/phys24-entry-points.md`) show two separate causes, and the WP has to keep them apart:

- **The surface's size.** From 0.01 to 1 m away from a wall 200 m long (a cuboid, a hull or a
  trimesh), the hit stops up to 1.5 cm short along the normal, at every angle including head
  on. It goes up to 2.5 mm past the face, and trimesh normals are up to 31° off. The same cast
  against a 4 m wall is within 6e-5 m, and against a 40 m wall within 3e-3 m. An 800 m height
  field floor is within 3.5 mm. This is the GJK size effect that PHYS-24 measured for contacts
  (`ci-logs/phys24-distance-by-size.md`).
- **A start near the surface** (a muzzle against a wall, 1e-4 to 2e-3 m away). The hit is up
  to 1 cm past the face, and 2 of 75 cases are missed. This is the near-start cast defect of
  PHYS-24's cast addendum (`reviews/phys24-plan-review.md` §1), not the size effect.

**Scope.** It shares the large-surface fix ruled in PHYS-24's Addenda 2 and 3: cuboids clipped
to the part near the query and hulls queried in an `f64` frame (PHYS-24), composites' parts
rebased into a query-centred frame (PHYS-29). The near-start rows need their own fix. `canary_a_ball_cast_stops_short_of_a_large_wall` in
`tests/entry_points.rs` pins today's short stop.

**What a short stop means for the server's verdict.** A projectile's server-side hit is the
first hit along its step. If a wall's hit stops short, the wall can win over a target standing
within about 1.5 cm of it (more at a glancing angle), so a fair hit is counted as
`projectile_in_cover`. That costs a legitimate shooter, not the server. A hit reported past a
face, from a start against a wall, could let a projectile reach a target behind cover thinner
than about 1 cm. The reviewer judges at the WP's review whether that touches anti-cheat.

**Built.**
- `ball_cast.rs`: a projectile's ball is a ray from its centre against the target grown by the
  ball's radius, solved in closed form in `f64` in the collider's own frame (its rotation
  normalised, `local_frame::rotate`): faces moved out by the radius where the foot is on the
  face, cylinders round the edges along their length, spheres round the vertices; the first of
  those the ray meets is the first touch. A cuboid takes a slab test of the grown box and its
  edges and corners only when the entry is off a face; a hull its polygon faces, edges and
  vertices; a triangle both sides; a mesh or height field its triangles under the ray in 2 m
  pieces, nearest first, stopping once a touch is within the pieces done; a compound its parts
  in `f64`-composed frames, the touch with its part index; a ball and a capsule their own closed
  forms; round forms their inner shape with the border added. A start within the radius is a
  hit at 0, `penetrating`, along the direction out of the nearest point (the near-start rows).
  Ties go to the lower triangle or part. A cylinder or cone, or a compound with one, still goes
  to parry. `+ − × ÷ sqrt` and conversions only; nothing allocated.
- `sweep_projectile` sets `SweepOptions::exact_ball`; every other sweep (cameras, NETC-46's
  extrapolation, `sweep`) is unchanged. The `test-faults` token `phys27`
  (`faults::set_exact_ball_off`) restores parry's cast.
- C8's rows (`tests/entry_points.rs`, `a_ball_sweep_is_exact_on_a_large_surface`): every
  projectile row, 0.01 to 1 m and 1e-4 to 2e-3 m from the 200 m cuboid and trimesh walls, the
  10 m hull and the 800 m height field, balls of 2, 5 and 20 cm, three yaws and five angles,
  stops within 4e-6 m along the normal with the normal within 0.02° (the test's own `f32` face
  normal), none missed (`ci-logs/phys27/entry-points.md`; parry's was 1.5 cm short, 2.5 mm
  past, 31° off and 2 of 75 missed). The canary keeps pinning parry's short stop under `phys27`.
- Unit tests (`ball_cast::tests`): box face, edge and corner by hand; a hull box against the box
  on 2,000 random rays; 3,000 random triangles against a reference marched in 1 mm steps and
  bisected on the exact distance (within 1e-9 m); a 0.25 m mesh swept by pieces against every
  triangle alone; a turned compound 300 m out against its parts alone.
- Cost: `bench_projectile_sweeps` (city scene, 2,000 rounds, half 2 cm balls), `phys27` and the
  head interleaved three times on a 4-vCPU host at load under 1: serial 1.65 to 2.18 ms → 0.90 to
  1.26 ms, on 3 workers 0.70 to 0.78 ms → 0.39 to 0.54 ms, the same 1,578 hits
  (`ci-logs/phys27/bench.md`).
- Security note: the hit is no longer short of a wall, so a target standing against cover is
  judged against the wall's true face, and a muzzle against a wall reports the wall at 0, never
  past it.

Person check (anti-cheat): answered by `reviews/p4-batch957-965-security.md` §4 (approved; F4.1 filed as ACHT-20).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 14: MARK; built in #964 (`d8f578151`); its person check answered by the delegated security ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### PHYS-28 Overlaps against a height field

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** `SceneQuery::overlap` reports a capsule, box, hull or cylinder overlapping a height
field. parry's `intersection_test` has no such pair: it returns `Err(Unsupported)` for every
shape but a ball against a `HeightField`. `overlap_local` reads any error as no overlap, so
`euc_gameplay`'s step-up probe (`clear_at`) never sees terrain built from a height field. It is
off the P3b → P4 gate, because no scene, starter or test world that P3b's gates run has a
physics height field. The soak yard is built from greybox blocks, and the only `HeightField` in
a gameplay or verification crate is `euc_voxel`'s render type. It is the first physics item to
start in P4.

**Scope.** Both parts stay:
- Overlaps against a height field are tested per triangle.
- An overlap error is never read as a miss. It is logged and counted, and the step-up probe
  treats it as blocked, which is the safe side for a step up.

**Other places that read an error as "nothing there".** Measured on parry's queries for a
capsule, ball, cuboid, hull and cylinder against a height field, a trimesh, a compound and a
cylinder: only `intersection_test` against a height field is unsupported today (and
`distance`, which no `SceneQuery` entry point calls). These sites would read an error as no hit
if one appeared:
- `core_contact` (`query.rs`, `.ok()??` on both of its `contact` calls);
- `contact_pair`'s general path (`_ => None`);
- `cast_pair` (`.ok()??`, used by sweeps, projectiles and the character's casts).

`closest_point` projects points and has no error path. The WP decides whether those three
count an error as well.

**Evidence so far.** `canary_a_capsule_overlapping_a_height_field_is_not_reported` in
`tests/entry_points.rs`. A capsule within 1e-5 to 1e-2 m clear of a box or hull wall can be
reported as touching (in 1 or 2 of 3 yaws). That is accepted as conservative and is not in
scope.

**Tests.** `a_probe_overlapping_a_height_field_is_reported` (`tests/entry_points.rs`, in place of
the canary): a capsule, box, hull and cylinder over the 800 m height-field floor at three yaws,
from 1e-5 to 0.2 m into it, are reported, a probe 1 cm clear is not, and `query_errors` does not
move. The other overlap and contact tests unchanged.

**Done when.** `cargo test -p euc_physics -p euc_gameplay`; `cargo run -p xtask -- ci`.

**Built (review).** Provisional on: nothing.

- `query.rs` `overlaps`: a height field is tested triangle by triangle under the probe's bounds
  in the field's frame (`HeightField::map_elements_in_local_aabb`), each through parry's
  convex-convex `intersection_test`; every other pair goes to parry as before.
- `counted` and `query_errors()`: an error from parry is counted process-wide and logged at the
  first and every power of two. A refused overlap test now counts as an overlap, so
  `euc_gameplay`'s `clear_at` reads it as blocked with no change of its own. The three other
  sites (`core_contact` and its whole-capsule hand-over, `contact_pair`'s general path and
  `cast_pair`) count and log an error too, and keep reading it as no contact or no hit: no
  measured pair errs there, and calling an unknown contact a hit would push a pawn along a
  normal nobody computed. The counter is a diagnostic only, in no state hash.

Still open:
- Contacts, casts and sweeps against a height field were already supported by parry and are
  unchanged; their accuracy on a large field is PHYS-27's and PHYS-29's.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "PHYS-28: MARK"; record `reviews/done-sweep/PHYS-28.md`.

### PHYS-29 Contacts against meshes, height fields and compounds far from their origin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | PHYS-24 | done |

**Goal.** A capsule's contact with a triangle mesh, a height field or a compound is as exact
anywhere on it as near its local origin. PHYS-24 clips every cuboid and queries every hull in
an `f64` frame (`local_frame.rs`), but a composite's parts are still queried in the
composite's own frame: their contacts lose about 3e-7 m per metre from that origin, so past
about 35 m they miss S4's 1e-5 bar (`ci-logs/phys24-cuboid-clip.md`; PHYS-24's Resolution has
the table). PHYS-24 warns at load for a composite that reaches past 35 m and counts it
(`PhysicsWorld::far_composites`). **On the P3b → P4 gate** beside PHYS-24 and PHYS-25; PHYS-25
PR B depends on it. Split from PHYS-24 by its Addendum 3 (`reviews/phys24-plan-review.md`,
delegated review, 2026-11-16), whose T3, T4, T8 and T9 follow in full.

**Scope (T3). Rebase every composite's parts into a frame centred on the query.**
- The core helper walks the parts itself, through the BVH or the height field's cell range
  over the query's AABB, in a fixed order. It keeps the minimum distance, with ties broken by
  part index, matching parry's `c.dist < best` rule. This is the same expansion into parts that
  PHYS-25 PR B's mover needs (Addendum 1 §3), so it is written once, here.
- Each part is queried with the segment at the origin, and the part's vertices and pose rebased
  in `f64` by PHYS-24's `local_frame` helper (`+ − × ÷ sqrt` and conversions only).
- Hulls already take the `f64` frame in PHYS-24; a compound's hull parts keep it.
- Mutations: the rebase removed, caught by the height-field boundary rows; the tie-break
  removed, caught by a hashed scene with equal-distance parts.

**Scope (T4). Re-measure triangles after the rebase. One rule for meshes and height fields, no
boundary exemption.**
- Rows: a 1 km trimesh of 2 m and of 10 m triangles, with the capsule at the middle, interior
  edges, boundary edges and corners up to 1 km from the origin; height fields with cells of 1,
  2, 5, 25, 100 and 200 m at the same placements; face-parallel touch rows at gap 0 for
  triangle edges of 10, 50, 100, 300 and 1000 m; S6's two-triangle meshes again.
- Bars: S4's, at every gap from 0 to the prediction distance.
- The cap: one triangle edge cap for trimesh and height-field triangles, the largest
  longest-edge with every row at or below 1e-5, halved, as a 2× margin by size.
- The face-parallel touch (PHYS-24's 2.7e-4 row, a 70 m triangle where GJK's witness lands
  25 m away) depends on triangle size and is measured here.

**Scope (T8, triangles and cells). What is refused at load.**
- If T4's cap is at least 50 m of edge, refuse over it now, at cook and at registration; the
  error names the triangle and its size.
- If it comes out below 50 m, nothing is refused. S10's mesh subdivision lands first, or in the
  same PR as the refusal, so ordinary greybox meshes still load. Until then an over-cap
  triangle draws one load-time warning per mesh, naming it. A 5 m-class cap is never refused
  without subdivision in place.
- Hulls over 10 m are already refused by PHYS-24; world extent is a warning.

**Scope (T9). S10 is amended.** It keeps hull plane-splitting and triangle subdivision, for
whatever T4's cap leaves. Its milestone stays P4, unless T8 makes mesh subdivision a
precondition for a refusal; then the subdivision part is pulled into this milestone as its own
WP and lands before the refusal.

**Pins.** Class B moves once more, only those PHYS-24's PR lists as expected to move here
(scenes with a trimesh, a height field or a compound). Each move is attributed to its own
switch and reproduces PHYS-24's values with the switch on. A pin outside that list that moves
stops the work and goes to the reviewer. Class A does not move.

**Evidence.** Full CI on a fresh target, debug-on, the mutations above, and the reviewer's
recheck before merge.

**Built (plan ruled in `reviews/phys29-plan-review.md`, D1 to D33 with Amendments 2 and 3).**
- `local_frame/composite.rs` walks a trimesh's BVH, a height field's cell range or a compound's
  parts over the query box (rounded outward, no allocation), queries each with the segment at
  the origin and the part rebased in `f64`, and keeps the nearest with ties to the lower part
  index (`rebase`). Triangles past the query box are cut to it at crossings computed the same
  from either end of an edge (`triclip`); hulls take their support map moved to the query
  (`hullshift`).
- D28 (`handover`): the parts' core results while the nearest part's core gap is at least
  `CORE_EXACT_GAP` (3e-3 m, `query.rs`, from `ci-logs/phys29-m4-epsilon.log`); below it,
  PHYS-24's composite path unchanged, bit for bit. The decision is made per composite on its
  nearest part.
- T4's cap: every row to 2 km edges measured within 2.1e-7 m (guarded at S4's 1e-5 m), so `MAX_TRIANGLE_EDGE_M` is 1 km, refused
  at cook (`euc_physics_cook`) and registration (`convert::check_triangles`). Nothing in the
  repository's tests, starters or examples is over it.
- D8: `COMPOSITE_WARN_M` and `far_composites` removed; `WORLD_EXTENT_M` (1 km) warns and counts
  (`PhysicsWorld::beyond_world_extent`). A public rename: a game that read
  `PhysicsWorld::far_composites` records it in its `docs/engine-improvements.md`.
- A height field's contact names the triangle holding its witness; parry gave 0, and below
  `CORE_EXACT_GAP` (PHYS-24's path) it is still 0. No reader of a contact's `subshape`
  depended on 0, and none may key on a height field's.
- F1 of `reviews/phys29-pr466-review.md`: the clip's polygon cannot overflow (a checked push,
  the whole rebased triangle queried on overflow or when every fan piece collapses when
  rounded; collapsed pieces skipped), with a 100,000-case fuzz test. The fuzz found the test
  reference's segment-through-triangle check comparing a rounded point to 0.0; it is a sign
  test now, and every graded row was rerun against it.
- D17 (Amendment 5): below a sheet the contact is finite, deterministic and main's, bit for bit
  (`below_a_sheet_the_contact_is_finite_deterministic_and_along_the_face`); the angle table is
  `ci-logs/phys29-d17-below-a-sheet.log`, PHYS-31's input.
- Tests: rows A to D, the 2.7e-4 row, far hulls, far triangles and compounds, holes, ties with
  decoys, shared-feature rows at 0 and 500 m against an `f64` reference, the bit-equality below
  ε, the crossing rule in `f64`, and no ShapeRef or cooked shape becoming a half-space or a lone
  triangle. Mutations: `ci-logs/phys29-mutations-final.log`. Measurements M1 to M4 and D14/D31 are
  in `ci-logs/phys29-*.log`.
- Tokens (`EUC_PHYSICS_BEFORE`) nest: `rebase` off is the whole of PHYS-29 off, so `triclip`,
  `hullshift` and `handover` go with it; each of those three alone turns off only its own change.
- Pins (`ci-logs/phys29-pin-matrix.log`): the trimesh core hash moves (under `rebase`,
  `triclip` and `handover`), and under `hullshift` the core-results and local-frame hashes;
  with every token off each returns to main's value. The wedge pinch and Class A do not move.
  The composite-scene hash and the shared-feature hash are new in PHYS-29, not pre-existing
  pins that moved; with `rebase` off they give PHYS-24's composite path.
- Cost (F6, `ci-logs/phys29-f6-back-to-back.log`): on the seed-1 soak, a yard with no
  composites, the server tick is about 5.6% slower than main at every percentile (p99 1692 µs to
  1788 µs), so the cost is on single shapes (the hull shift or the enumerator's entry path).
  PHYS-25 PR B's benches must show where it goes, since the mover multiplies queries.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/wp-done-and-netc31-ruling.md` Addendum 1, F1 and F5, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-30 A single shape's core query down to the exact gap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-29 | done |

**Goal.** A character capsule's contact with a single flat-faced shape is exact at its edges
and vertices down to `CORE_EXACT_GAP` (3e-3 m) of core gap. Today PHYS-24 hands a flat-faced
shape over to parry's whole-capsule query below `CORE_HANDOVER` (1e-2 m), and at an edge or
vertex that query is 5° to 89° off with depth errors up to 0.3 m (h = 1e-2 to 1e-5); the band
was measured only in face regions (`ci-logs/phys29-m1-mechanism.log`, a lone box and hull with
the low end over their own edge and corner). Filed by D23 of `reviews/phys29-plan-review.md`
(Addendum 2, delegated review, 2026-11-16) and split by D30 (Addendum 3): this WP is the
threshold change, PHYS-31 the rest. **Off the P3b → P4 gate.**

**Scope (D30).**
- Lower the single-shape threshold to `CORE_EXACT_GAP` (E1 of `reviews/phys30-plan-review.md`),
  the one constant PHYS-29 named for composites
  (`ci-logs/phys29-m4-epsilon.log`: every row passes at 1e-3; the first to miss below it is the
  hull at the 10 m cap, 0.11° to 0.18° at 5e-4). D23's first PR, under its own `test-faults`
  token, not PHYS-29's.
- Before the change, re-prove at 3e-3: PHYS-24's deep rows, the continuity test across the
  handover, the radius `debug_assert` (r > 4·ε), and the character suite; list the pins that
  move before the PR.
- Rows: single cuboids, hulls and both round forms with the low end over their own edges and
  corners, gaps 0.1 to ε, offsets 0 and 500 m, against an `f64` reference, at PR 1's bars
  (0.1° and 2e-7 m).

**Pins (E6).** Its own token moves the core-results and local-frame hashes, each in a
four-value form with `hullshift`; nothing else moves under any token combination (the trimesh
core, composite-scene and shared-feature hashes, the wedge pinch, `capsule_pair`, and Class A).

**Evidence.** Full CI on a fresh target, debug-on, the mutations of E8 (the threshold at 1e-3;
left at 1e-2; each of the three sites left at 1e-2; the token's path skipped; PHYS-24's
composite path given ε; `phys30` not implied by `rebase`), a cost bench at resting gaps, a
loopback soak equal to main's, and the reviewer's recheck before merge.

**Built (review).** A single flat-faced shape hands over to the whole capsule's query at `CORE_EXACT_GAP` (3e-3 m), not `CORE_HANDOVER` (1e-2 m). The rule is E1's: `single_handover()` is `CORE_EXACT_GAP`, or `CORE_HANDOVER` under the `test-faults` token `phys30` (`set_exact_handover_off`) and whenever `composite::rebases()` is off (`phys24`, `clip` and `rebase` imply `phys30`). `core_contact` reads it once and passes it down (`core_contact_within`) to the cuboid clip, the hull frame, the general path, a round shape's inner shape and a compound's parts. A composite below `CORE_EXACT_GAP` passes `CORE_HANDOVER` itself into PHYS-24's path (`as_pr1`), so in the shipped build `single_handover()` is a constant and the cuboid's path reads no thread-local. The composite path's own `CORE_HANDOVER` arguments are unchanged. The radius `debug_assert` stays at `r > 4 · CORE_HANDOVER`, which is stricter than E4(c)'s `r > 4ε` for single shapes and is the composite path's own; it is kept, not re-proved.
- **Rows** (`local_frame/tests/phys30_rows.rs`), graded against `f64` references:
  - **Shapes:** cuboids of 1, 10 × 1 × 10 and 100 × 40 × 100 m, box hulls of 1 m and 10 m (the cap), and a round cuboid and a round hull (0.45 m plus 0.05 m).
  - **Placements:** each shape's face, an edge and a corner, at 112 rotations.
  - **Gaps and offsets:** core gaps 0.1, 3e-2, 1e-2, 5e-3 and `CORE_EXACT_GAP` + 1e-4 m, predictions 0.1 and 0.5 m (E4(e)), offsets 0 and 500 m.
  - **E5's added rows:** an upright capsule beside each shape's vertical edge, 4 m tall at 24 yaws, its segment parallel to the edge; and a lone triangle's face, edge and corner, graded against `segment_triangle`.
  - **Round shapes:** the core gap is to the inner shape, as `core_contact` measures it, so the round rows sit inside the border. The first build placed them past it, where neither threshold applies.
  - **Results:** every row meets 0.1° and 2e-7 m (5e-7 m for the triangle, whose worst is 1.97e-7 m). The worst normal is 0.028° and the worst |dist| on boxes and hulls is 1.8e-7 m.
  - **The lowest gap** sits 0.1 mm above ε, because 500 m out the f32 placement (about 3e-5 m) can put the core under ε.
- **With `phys30` off** (`with_the_handover_at_one_centimetre_the_edge_and_corner_rows_miss`): every edge and corner row misses the bars, by up to 13.6° and 0.13 m. That covers the cuboids, the hulls, the round forms, the vertical edges and the triangle.
- **E8's path test** (`phys30_paths::the_handover_is_at_the_exact_gap`): a test-only counter, `faults::handovers`, counts the handovers. It rises by one at 0.99ε and not at 1.01ε, per shape (a cuboid, a hull, both round forms and a lone triangle), at a face and an edge. With `phys30` off it rises at both.
- **E3's confinement test** (`with_phys30_off_every_query_is_mains_bit_for_bit`): the sweep runs every query with `phys30` on and off and compares the two.
  - **What it sweeps:** cuboids of 0.5 m, 10 m and 1 km, hulls of 2 m and 10 m, both round forms and a lone triangle. Each at its face, edge and corner, at core gaps −r/2 to r + prediction (each at least 1 mm from the band's ends), 32 rotations, offsets 0 and 500 m, and predictions 0.1 and 0.5 m.
  - **The result:** the two are bit-equal everywhere outside `[CORE_EXACT_GAP, CORE_HANDOVER)`, and they differ inside it.
- **E2's test** (`phys30_compound::below_the_exact_gap_a_compounds_neighbour_keeps_phys24s_handover`):
  - **Scenes:** a compound of two flush cuboids and one of a cuboid and a hull, with the neighbour's top 4 mm lower, so the core is under ε to one part and in the band to the other's edge. Also a trimesh and a height field 500 m from their origin.
  - **Placements:** core gaps 1e-3 to ε − 1e-6, 24 yaws, tilts of 0, 30 and 60°, offsets 0 and 500 m.
  - **The literal:** 6,480 contacts hashed bit for bit (distance, normals, points, part index) against `c53bd8b2…`, recorded on main ee0fb236 with the same file (`ci-logs/phys30-e2-literal-on-main.log`).
- **E4(a):** `within_the_handover_the_push_is_along_the_face` gains rows at ε − 1e-5, ε − 1e-4 and ε − 1e-3 for the cuboid, the hull and both round forms.
- **Mutations** (`ci-logs/phys30-mutations.log`, one run on a clean tree, each mutant alone): all 8 are caught.
  - The threshold at 1e-3: caught by the path and confinement tests and both hashes.
  - The threshold left at 1e-2: caught by the path, confinement and rows tests.
  - Each of the cuboid, hull and general-path sites left at 1e-2: caught by the path test and the rows.
  - The token's path skipped: caught by the confinement test and the `phys30`-off rows.
  - PHYS-24's composite path given ε: caught by E2's test.
  - `phys30` not implied by `rebase`: caught by the trimesh-core and shared-feature hashes' `rebase`-off values.
- **Pins that moved, both attributed to `phys30` (E6's pair):**
  - `the_core_results_hash_the_same_on_every_build`: dc932072… → c68535c6….
  - `the_local_frames_hash_the_same_on_every_build`: 54ade386… → 6bc5fda1….
  - Each test asserts main's value with `phys30` off, and PHYS-24's with `hullshift` off as well.
  - Nothing else moved in the full CI at ab40afbb (`ci-logs/phys30-ab40afbb-ci.log`).
- **Cost (E1, `ci-logs/phys30-cost.log`):** main and head ran back to back, twice, on a shared 4-core host whose run-to-run noise is larger than 1%.
  - **Shipped build** (`mover-cost`, no `test-faults`): every scene's mean is within noise. For example, the wall at 0 m was 12.3 and 17.3 µs on main against 12.2 and 12.4 µs on the head.
  - **`core_contact` at resting gaps** (`phys30_cost`): the fastest of two medians, summed over the eight rows, is 90.7 ms on main and 86.5 ms on the head.
  - **In the band (5e-3):** the head is 6 to 8 times faster, because the core replaces EPA there.
  - **Why the cost is unchanged:** in the shipped build the threshold is a constant passed by value, so the resting path runs the same code as main.
- **Soak (V7, `ci-logs/phys30-soak.log`):** one loopback net soak, 10 minutes, 16 clients, seed 1, on main and on the head back to back. The `net_soak.json` reports are equal key for key, apart from the four wall-clock fields (`wall_s` and the server tick times).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/phys30-ver22-pr565-review.md` V12 to V16, on #568 (merged as a23930bc on e3dc3ebc), with `ci-logs/phys30-targeted-75f2c7e5.log` (a header, every step exit 0; nothing in `engine/` changes between 75f2c7e5 and a23930bc). Every dependency is `done`.

### PHYS-31 Edges and vertices below the exact gap, and segments inside a solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-30 | done |

**Goal.** A capsule's contact is exact below `CORE_EXACT_GAP` (3e-3 m) of core gap, on single
shapes and composite parts alike, and a segment inside a solid gets a depenetration result
that never goes through. Until it lands, single shapes (PHYS-30) and PHYS-29's composites keep
main's behaviour between 3e-3 m and 0: wrong by up to the measured angles at shared features, but never through
(`reviews/phys29-plan-review.md` D28, D33 and Amendment 3). Split from D23 by D30.

**Scope (D23).**
- Under ε, an `f64` closest-feature re-solve: from GJK's closest features, recompute the
  closest points in `f64` from the `f32` inputs with `+ − × ÷ sqrt` only. A face gives the
  face normal; an edge or a vertex the exact difference. M2 measured the core path alone
  (clip and hull frame, no handover): single-shape edges and corners meet PR 1's bars down to
  3e-4 and not at 1e-4 (a cuboid edge 82°, a triangle edge 0.58° with 5 of 72 through)
  (`ci-logs/phys29-m2-rule-and-epsilon.log`).
- A segment inside a solid: a depenetration result with its own bar (never through, finite,
  deterministic, no worse than today). A union-aware depth over overlapping parts is a
  candidate to measure. Today compound parts entered at a seam go through in 1 to 33 of 72
  cases at −1e-3 to −r/2, on main and under PHYS-29 alike.
- A capsule whose core has crossed a trimesh or height-field sheet (PHYS-29's D17, Amendment 5):
  main's push is up to 90° off at shared vertices and on faces deeper than about 1 cm, and
  points down through the sheet in 366 of 5,184 measured cases
  (`ci-logs/phys29-d17-below-a-sheet.log`); for terrain, down is falling through the world.
  The bar here is "never through".
- Rows that must pass, from PHYS-29's evidence: the compound seam rows
  (`ci-logs/phys29-d14-flush-pair.log`) and D31's flush-cuboid rows, two separate cuboid
  colliders flush at a seam and entered there (`ci-logs/phys29-d31-entered-flush-pair.log`);
  PHYS-29's shared-feature rows (a 1 m grid trimesh, a height field, a two-cuboid compound,
  offsets 0 and 500 m) extended below ε to 1e-5.
- Rejected by the ruling: a lifted query, and a blanket face-normal fallback.

**Milestone.** P4, off the P3b → P4 gate, as the reviewer recommends (a capsule reaches the
band only when sunk by at least r − ε; PHYS-25 PR B's mover queries at a core gap of about r;
PHYS-29's M3 found no contact query with a core gap under 1e-2 in the course crossing, the seam
spawn or three soak-yard runs; one step-up shape cast in seed 3 started 4 cm inside a single
cuboid, a cast PHYS-25 PR B removes, `ci-logs/phys29-m3-band-entries.log`). The coordinator sets it. If a band entry is found in normal play,
outside a spawn, it moves onto the gate.

**Pins.** Its own `test-faults` token: it moves the core-results and local-frame hashes,
PHYS-24's tripwires and PHYS-29's shared-feature hash, and lists the hashes that move before
the PR.

**Built.** `local_frame/band.rs` (`band_contact`), called from `core_contact` (`query.rs`)
whenever the query below it handed a flat-faced shape over to the whole capsule's query, which is
exactly when a single shape's core is under `CORE_EXACT_GAP` or a composite's nearest part's is
(`note_handover` at both handover sites; the test is the core's own distance there, not the
handed-over result's, which is up to 0.3 m off). Two more cases enter it: a lone triangle whose
segment query found nothing (parry's GJK on two flat shapes lost 10 of 224 placements 3e-5 m off
an edge), and a height-field result that points under the field's top. Everything is in `f64` in
the shape's axes with the capsule's centre as origin, `+ − × ÷ sqrt` only.
- **Outside, below ε.** Each part clear of the segment takes PHYS-32's precise mode (GJK on the
  `f32` inputs in `f64` to a relative tolerance of 1e-14): its unit is the exact difference at an
  edge or vertex and the face normal at a face, to the certificate's chord. A composite takes the
  nearest part by its `f64` gap (`Certified::dist64`, added): two triangles' gaps at a shared vertex
  differ by far less than an `f32` step, and ordering by the `f32` gap picked a neighbour's edge
  0.24° off at 1e-5 m.
- **A segment inside a solid** (cuboid, hull, round forms, a compound's convex parts): the
  separating-axis depth along every overlapping part's face normals and the segment's direction
  crossed with each part's edges; the push is the axis that clears every overlapping part at once
  with the least travel, and a part the push would move the segment into joins and the axes are
  taken again (up to 8 rounds). A seam inside one compound is therefore never an exit. Finite and
  deterministic; it never pushes through a solid.
- **A segment across a sheet** (mesh or height-field triangles, a lone triangle): only a
  triangle's front is an exit (a mesh's wound normal; a height field's top). The segment has
  crossed when it pierces a triangle (a height field: or lies under one); then every triangle with
  part of the segment behind it within its outline counts, and the push is the crossed front
  normal that clears them all with the least travel. "Never through" holds by construction: every
  candidate is a front normal. (Since PHYS-80 what the segment is behind but has not pierced is passed over
  where it faces away, and the nearest front is taken where none clears all.)
- **Not covered** (the caller keeps its result): a compound with a ball, capsule, cylinder or other
  curved part, and a half-space. A mesh segment wholly behind a triangle without piercing any is
  left as before (an open mesh has no inside to tell it from the far side of a thin wall).
- **The token** `phys31` (`set_band_off`, `band_off_guard`, `EUC_PHYSICS_BEFORE=phys31`); `phys30`,
  `phys24`, `clip` and `rebase` imply it, so every older token shows the value it pinned.
  `faults::bands` counts band answers.
- **Rows.** `phys31_rows` (PHYS-30's single-shape rows at core gaps ε − 1e-4, 1e-3, 3e-4, 1e-4,
  3e-5 and 1e-5 at the origin, and down to 1e-4 at 500 m, where the `f32` placement rounds by
  about 3e-5): every face, edge, corner, vertical-edge and lone-triangle row meets 0.1° and 2e-7 m
  (worst 1.5e-8 m); with the band off the same rows miss by up to 67° and 0.33 m. `query.rs`:
  `below_the_exact_gap_composite_rows_are_exact` (the shared-feature floors, 0.99ε to 1e-5, at
  0.1° and 2e-7 m), `below_a_sheet_the_push_is_never_through` (mesh, grid mesh, height field and
  one-triangle mesh at −1e-5 to −r/2: straight up within 0.1°, the depth within 1e-6 m),
  `a_segment_wholly_under_a_height_field_is_pushed_up`, `a_compound_entered_at_its_seam_is_pushed_out_of_its_top`
  (D14's seam rows, −1e-5 to −r/2), `a_segment_inside_a_single_solid_leaves_by_the_nearest_face`, and
  `the_band_answers_below_the_exact_gap_and_nowhere_else` (the band counter at every placement
  under ε and inside, never at 1.01ε and above, where every result is bit for bit the band-off
  one).
- **Pins moved, all attributed to `phys31`** (each asserts the old value with the band off):
  the core-results hash 56e02747… → c3e674cc…, the local-frames hash 6bc5fda1… → 24c07ac0…, the
  trimesh-core hash 0bb74a5b… → 8cfb180c…, and the shared-feature hashes 2a13b0a2… → 616f983d…
  (0 m) and 6fe7c1d8… → 4a453890… (500 m). PHYS-30's compound literal, its confinement sweep, D28's
  bit-for-bit composite test and the D17 record below a sheet run with the band off.
- **Not done here.** D31's rows (two separate cuboid colliders flush at a seam) need the union
  across colliders, which one collider's query cannot see; each collider alone pushes out of its
  own nearest face, which at the seam can be sideways into the neighbour. That is the mover's
  (or a scene-level union) and is left open. The full E8-style mutation set, the cost bench and a
  soak were not run; the band adds a thread-local write and read per `core_contact` on the hot path
  and runs only on a handover, and it allocates (its part lists), so it is outside the warm
  allocation-free guarantee where it runs. Filed as PHYS-48 with the band's allocations (sweep-all-c-ruling).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 15: MARK WITH FILING (PHYS-48); built in #948 (`f90a732b2`); D31's rows and the band's allocations filed as PHYS-48; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### PHYS-32 A precise mode of the core contact query, with a certificate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-29 | done |

**Goal.** A caller that uses a contact's normal as the gradient of its gap, and its gap as a
bound, gets both with a per-query proof of their error. The default query finds the closest
points only to its gap tolerance Δ, and a closest point found to Δ in distance is off by up to
√(2Δ/D) in direction at core distance D: PHYS-25 PR B's measurement found triangle normals
8.9e-4 rad from the gradient of an `f64` reference whose gap agreed to 1e-7, already at 0 m,
and cuboid normals 1.4e-4 rad off (`ci-logs/phys25-prb-measure-m1-m5.log`, "Addendum: R21").
The default normal meets its 0.1° contract; only a proof needs more. Filed by R31 of
`reviews/phys25-prb-measurement-plan-review.md` (Addendum 4, delegated review, 2026-11-16).
**A prerequisite of PHYS-25, so on the P3b → P4 gate.**

**Scope (R31).**
- An opt-in precise mode of the core contact query. In the rebased frame and in `f64`, either a
  closest-point iteration to a relative tolerance of about 1e-14, or a closed form for a capsule
  against one triangle or a cuboid. It returns d (`f32`), d_lo (a certified lower bound on the
  gap), n, a certified bound on |n − n*| with n* the gap's gradient (the chord, H3 of
  `reviews/phys32-pr480-review.md`, in place of an angle θ_q) and the feature.
- The certificate needs nothing of GJK but its final direction u: L, the least of u·c over the
  Minkowski difference C from the two supports exactly, bounds the core distance below, and a
  real point of C of length U bounds it above (H2), so |u − n*| ≤ √(2(U − L)/U) and
  d_lo = L − r, each less the stated `f64` rounding: a pad derived operation by operation,
  transforms included, and the rounding of the capsule's centre as one shift common to the
  part, which enters the normal linearly (H4). `+ − × ÷ sqrt` only, so it is the same on every
  target (H3). No certificate for a non-finite value (H1).
- Every convex part class: triangles of meshes and height fields, cuboids, hulls, capsules and
  convex compound children.
- The default mode stays bit-identical: every existing pin test passes unchanged, including the
  core-result and local-frame hashes. A tolerance is a proof constant, not a setting.

**Tests (R31(c), amended by H5 to H8).** At least 10⁵ queries per class (triangle, field
triangle, cuboid, hull, capsule, ball, round cuboid, round hull, compound child), over faces,
edges and vertices, structured cases (an upright capsule against axis-aligned faces, edges and
vertices; flat and vertical triangles; flat field cells; slivers), large parts (cuboids to
500 m, triangles to 1 km, hulls at the 10 m cap), gaps from −r/2 to 0.6 m (dense at skin ± 2τ,
and 0), and origins 0 to 1,088 m, against an independent double-double reference with the
gradient in closed form:
- soundness: 0 cases with |n − n*| over the bound or d_lo over the reference gap, each with the
  reference's own error budget and no `f32` floor (the floor belongs to PHYS-25's `f32`
  conversion), and the smallest margins printed;
- the pad's own check: the computed L against a double-double L along the same direction, and
  the common shift against its bound, each within half; and U plus the shift bound at least the
  reference's core distance (with its error), the smallest margin printed;
- counts per class of queries on the double-double path, polishes that ended still raising L,
  skipped placements and cores under r/2;
- loose certificates: 10⁴ queries per class at a tolerance of 1e-6 and 1e-3 and at caps of 2
  and 3 iterations, with max |n − n*|/bound printed;
- tightness: the bound ≤ 2e-6 for parts up to 10 m, and at most 2·√(2·pad/D) above that;
  |d − d_ref| ≤ 1e-7 m and d_ref − d_lo ≤ 2e-7 m; maxima, iteration counts and how each run
  stopped printed;
- mutations, run once and logged: each of a zero pad, the radius not subtracted, the bound
  halved, an early stop, a wrong support and the plane projection in place of a real point is
  caught (the last by `a_thin_triangle_cannot_lower_the_upper_bound`, which runs through the
  query's own certificate function; the per-query U bar does not trip on it); of the double-double
  path off, `upper` for `upper_dd`, the polish discarded and the 2·shift/L term dropped, the first
  and third are caught, `upper` is sound on its own (the double-double U only tightens, within the
  bars), and the shift term's use is pinned by K1 (PHYS-25 PR B);
- cost: time per query in each mode and class, single-threaded, release build (R31(d)).

**Pins.** None move. A change to the default mode would be a Class B change behind its own
fault token and is not in this WP (R33).

**Done when.** `cargo test -p euc_physics`; the pin tests unchanged; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/wp-done-and-netc31-ruling.md` D9 to D11 and Addendum 1, F5, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PHYS-33 Callers that use a query normal as a gradient

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-32 | done |

**Goal.** Every caller whose correctness argument treats a core-query normal as the gradient of
the gap, or the gap as a bound, either holds with the default normal's accuracy (θ ≤ √(2Δ/D))
or uses PHYS-32's precise mode. Filed with PHYS-32 by Addendum 4 of
`reviews/phys25-prb-measurement-plan-review.md`. **Off the P3b → P4 gate.**

**Scope.** Audit swept CCD, the ground snap, the slope limit, navigation bakes and the callers
of PHYS-24, PHYS-29 and PHYS-30's paths. For each, the audit records whether it uses the
normal as a gradient or in a bound, and moves each that needs it to the precise mode. Solver
contacts and the credit rule need no change (Addendum 4 (d)). A change to the default mode is
a Class B change behind a fault token reproducing today's normal bit for bit, with its own pin
list.

**Done when.** The audit table is in the PR. Each moved caller has a test showing its bound
holds with the certificate. `cargo run -p xtask -- ci`.

**Built.** No caller needed moving: PHYS-25 PR B already put every swept query of
the character on PHYS-32's precise mode, and no other caller in scope reads a core-query normal
as a gradient or its gap as a bound. Read on `main` at this WP's base. θ below is the default
normal's error, at most √(2Δ/D) (8.9e-4 rad measured on triangles, PHYS-32).

| Caller | What it reads | Gradient or bound? | Verdict |
|---|---|---|---|
| Swept CCD: rapier's CCD solver (`world.rs`) | rapier's own time of impact | Neither: never calls the core query | No change |
| Swept queries: `SceneQuery::sweep_local` (casts, projectiles, PHYS-27's exact ball cast) | parry's shape cast or `ball_cast`'s `f64` cast | Neither: never calls the core query | No change |
| The mover's advance (`character/mover.rs`, PHYS-25 PR B): detection, placement, final check | Certified samples (`precise::contact_at`), face-plane lines (`precise::face_lines`), the call's earlier samples | Both: the slope of every line is u·dir from the certificate, offset by `dist_lo` | Already precise |
| The mover's fallback where PHYS-32 gives no certificate (cylinder, cone, touching cores) | The default query's `d` and `n` | The line is values-only (`d − 1e-6 − |x − t|`, slope 0, `Line::at_pose` takes −|P − E|), so no bound reads `n` (mutant 44 guards it). `n` picks "approaching" (`n·dir < TANGENT`) and weighs ρ's pose rounding: a choice of branch and a term whose error from θ is θ·√3·ulp(1,088 m) ≤ 2e-7 m, inside ρ's 1e-6 | Holds with the default; precise mode has no answer to give |
| Ground snap, step-up and the ground probe (`probe_place`, `descend`, `step_up_mover`) | The mover's stops | As the advance | Already precise |
| Slope limit (`walkable`, `clip`, the crease) | The stop's normal: the certificate's u when certified | Neither: a classification by `cos_max_slope` and a slide direction; the next advance proves its own stop | No change |
| Depenetration (`character.rs` `depenetrate`, through `contacts_local` and `contact_pair`, the PHYS-24, PHYS-29 and PHYS-30 paths and PHYS-31's band) | Default `dist` as depth, `n` as push direction | Neither as a proof: each push re-queries, and the loop stops within 1e-4 of the skin. A push p along n raises the gap by at least p·cos θ: under 2e-7 m short for p ≤ r + 2·skin | Holds with the default |
| The push credit rule (`credit`, `kept_character_push`) | Depenetration's pushes | Excluded (Addendum 4 (d)) | No change |
| Solver contacts (rapier's narrow phase) | rapier's manifolds | Excluded (Addendum 4 (d)) | No change |
| Navigation bakes (`euc_nav_build` `PhysicsSource`) | `SceneQuery::triangles`: collider triangles, slopes from their own geometry | Neither: never calls the core query | No change |
| `faults.rs`, the agent surface, tests | Measurement and the `physics_raycast` tool | Neither | No change |

The default mode is unchanged, so no Class B token and no pin moves. Since no caller moved,
there is no new test; the mover's existing mutants already catch a default normal read in a
bound (41: slope from `n`; 44: a values-only line given `n` as its shift).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 16: MARK; built in #994 (`a9407c3c9`); retro read in the ruling (no review named #994); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.


### PHYS-34 The precise query's cost: allocation-free, one tightness cap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | PHYS-32 | done |

**Goal.** PHYS-32's precise mode is cheap enough for PHYS-25 PR B's mover to make every swept
query with it. Filed by R77 of `reviews/phys25-prb-measurement-plan-review.md`; the plan is
`reviews/phys34-plan.md` and its ruling, conditions G1 to G18, is `reviews/phys34-plan-review.md`;
the PR's review, with its named fixes N1 to N11, is `reviews/phys34-pr507-review.md`.
**Merges before PHYS-25 PR B.**

**Scope.**
0. The support line (R55) and face-plane lines (R56) with their unit tests (G7).
1. No steady-state allocation (H11): fixed arrays for the covered classes, the simplex and its
   weights in `[_; 4]`, a hull buffer per thread taken while in use (G4); a golden of every
   result field, bit for bit, before and after (G5).
2. One tightness cap, `TIGHT_PADS` = 1.5 pads (PR 507 review N1): the double-double polish
   where |v| − L exceeds it, and U with no size term, in `f64` charged to the simplex
   (8·EPS·Σwᵢ|cᵢ|) where that is within it of L, else in double-double (G2; the bar's 2 pads
   less half a pad, see `local_frame/precise.rs`'s `certify`).

**Rejected: closed forms as GJK's warm start (J9, G1; G15).** A prototype converged in 0
iterations but cost more than the 1 to 4 iterations it saved: per query, a field triangle 309 →
458 ns and a mesh triangle 427 → 467 ns, a cuboid 33 to 133 ns faster, and the open field's mover
time unchanged. The rejection rests on time alone: the tightness failures first charged to it
(1,139 of 10⁵ large triangles, 147 of 10⁵ large cuboids) were G2's first form's, which fails the
same bar without it, and are gone with G2 as corrected (`ci-logs/phys34/time-by-class-g1-prototype.log`,
`bars-g1-prototype.log`, `bars-g2.log`, `g1-warm-start-prototype.diff`,
`reviews/phys34-g1-g10-report.md`).

**Done when.** G6's allocation test reads 0 for every class; PHYS-32's bars hold on every path;
the fine path's rate and the time per query by class, before
and after; G8's mutations caught, as amended (PR 507 review, (e): the pad cut to a 32nd caught by
H8, the pad halved recorded as a survivor with its observed margin); `cargo run -p xtask -- ci`;
a debug-on run (G9).

**Follow-ups (not conditions).** Filed as PHYS-41 (delegated review, Decision Maker, 2026-11-22). The ball is the one class slower than main per query, 194 →
247 ns at abac53d3 (197 → 235 at 88ab053c; `ci-logs/phys34/time-by-class-abac53d3.log`; N8);
find why and bring it back to main's cost. A second golden digest on the
production paths, so later changes see any bit change in the precise query, not only on the
paths as cut (N11).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B4 (sample, read at C depth, passed), with its measured items from `ci-logs/phys34/` at abac53d3 and PHYS-41 filed; record `reviews/done-sweep/PHYS-34.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### PHYS-35 Dense floors' query cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-25 | done |

**Goal.** A character on a dense mesh floor (0.25 m triangles and finer) costs no more per tick
than today's controller, with PHYS-25 PR B's mover. Filed by R77 of
`reviews/phys25-prb-measurement-plan-review.md`; PR B reports dense floors only (R74(6)).
**Off the P3b → P4 gate.**

**Scope.** Measure dense floors and row M under PR B's mover, by class and by kind; find the
lever (candidate culling, face-line screening, a per-mesh cache) and apply it within the
mover's proof.

**Done when.** Dense floors and row M meet R84(4)'s 2× of today's, measured as R76 says;
`cargo run -p xtask -- ci`.

**Built.**
- Measured first (main d82d9b5; the same figures under `phys35` in `ci-logs/phys35/cost-phys35.md`):
  on dense floors the mover made
  171 (0.25 m) and 771 (0.1 m) part-queries a pawn-tick, nearly all in the three downward probes
  (the `was_grounded` probe, the snap and the ground probe): every triangle under the capsule's
  box was sampled at t = 0, then bounded and placed, though the probe stops at t = 0 on the
  triangle under its axis. Row M made about 20. The lever is candidate culling.
- The reach bound (`Ctx::reach_bound`): the distance between a part's box and the box of the
  capsule's core segment swept over `[0, t]` on the exact line, in `f64`, less the radius and a
  pad of 1e-6 m plus 16 `f32` ulps of the largest coordinate (the part box's rounding and the
  assigned pose's offset from the line). An advance detects its candidates nearest first by
  the bound over the whole move; once a stop is found at t, a part whose bound over `[0, t]` is
  above the skin is left out, as a part outside the candidates' box is. It is at least the skin
  away at every pose up to the stop, and t only falls in the final check, so it can be neither
  the stop nor under the level at the checked pose. The stop is still the least t and, among
  equal t, the first in collider-then-part order, and the parts reach the final check in that
  order. The probe's start pass skips a part whose bound at the centre is at or above its bar,
  as it skips one its lines bound there, which leaves its answer unchanged. Counted as
  `MoverCounters::reach_culled`; the `test-faults` token `phys35`
  (`faults::set_reach_cull_off`) restores every candidate.
- Dense floors and row M are now under R84(4)'s `Stress` bar in `phys25_cost` (they were
  `Reported`). Result on a 4-vCPU host at load under 1 (`ci-logs/phys35/cost-head.md`, and
  `cost-phys35.md` for the same run without the cull): the dense floors make 11 to 30
  part-queries a pawn-tick (171 and 771 without), with mean 0.16× to 0.24×, p99 0.10× to 0.30×
  and replay 0.12× to 0.25× today's controller's (0.85× to 1.26× without); row M 7 to 8
  part-queries (about 20), mean 0.58× and 0.61×, p99 0.55× and 0.52×, replay 0.43× and 0.49×
  (about 1.0× without). The run's other failures are main's, in both arms: PHYS-39's crowds and
  stairs at 1,000 m and the crowd valve uses at 0 m.
- `tests/phys35_cull.rs`: on 21 cost scenes (dense floors, row M, the 2 m trimesh, the wall, the
  corner, stairs and the crowd of 16, at 0 and 1,000 m, the wall at 1,088 m) every pawn-tick ends
  at the same feet bit for bit, grounded alike, with the cull and under `phys35`; on the dense
  floors the part-queries fall from over 100 to under 40 a pawn-tick.
- The mover's rows and grader (all 17 `rows_*`, R5's mutations among them) pass with the cull
  and under `phys35` (`ci-logs/phys35/rows-head.log`, `rows-phys35.log`): every error, false-stop
  and miss column is the same in both; only the query and graded-line counts fall. No pin moved:
  the whole `euc_physics` suite passes unchanged but `reused_samples_are_lower_bounds_along_a_later_advance`,
  which now runs with the cull on and off (with it, a wall out of reach is left unsampled, so
  fewer lines are reused: the floor is 50 on, 100 off).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 17: MARK; built in #964 (`d8f578151`); retro read in the ruling (no review named #964); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### PHYS-36 Projectile sweep budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | — | done |

**Scope.** `bench_projectile_sweeps` measures about 24 ms on the 4-vCPU CI machine against the
module spec's row (2,000 sweeps in 0.5 ms, hard limit 1.0 ms), and the nightly `gate.perf`
reports it as `HardLimitExceeded`; nothing owned it. Build the bench scene the row names (city
statics plus dynamics; today's is 50 walls 40 m across), then bring 2,000 sweeps under the hard
limit, by running the batch on kernel jobs as `batch_raycast` does or by culling better, or
record a person's budget change. Off the P3b → P4 gate. Filed by the PHYS-03 done ruling
(`reviews/done-sweep/batch1-ruling-b.md` B10), which carries PHYS-03's Still open line here.

**Spec.** [physics.md](../../modules/simulation/physics.md) (scene queries, the projectile
budget row), PHYS-03.

**Built (review).** Batch 6b-2 (`plans/p4m-b6b-plan.md`), under the plan ruling's PHYS-36 line
(ship the improvement with measured numbers, keep the budget, file any gap).
- Culling: `sweep_local` culls by the shape's bounding sphere, takes each candidate's entry
  distance from its loosened box, and casts candidates nearest entry first, stopping once an
  entry is past the best hit (up to 64 on the stack, then every candidate in tree order with
  the same pruning). The result equals casting every candidate, and nothing is allocated.
- Jobs: `SceneQuery::sweep_projectiles_on(jobs, …)` runs the Morton-ordered batch on kernel jobs
  in chunks of the world's batch bucket, as `batch_raycast` does, and equals the serial batch
  at any worker count (`city_batches_match_on_jobs`, 0, 1 and 3 workers). It allocates its
  chunks; the serial `sweep_projectiles` still allocates nothing once warm.
- Scene: `bench_projectile_sweeps` now builds the row's scene: city statics (a 240 m ground
  slab, a 12 × 12 grid of blocks 6 to 60 m tall with parapets and rooftop boxes) and 300 dynamic
  crates and cars, 2,000 rounds at 900 m/s from street level, half points and half 2 cm balls
  (1,578 hit).
- Ballistics (review B1): `fly_projectiles_seen`, the game's only caller, runs the batch with
  `sweep_projectiles_on` when the world's `SimJobs` has workers and the serial batch otherwise
  (`euc_gameplay_weapons/tests/ballistics_jobs.rs`: 500 shots, the same fates at 0, 1 and 3
  workers).
- Culling's tests (review S2): `culled_sweeps_equal_casting_every_candidate` compares `sweep`
  and the point batch against each body swept alone, on the city (the sorted path) and on 160
  ragged walls (past 64 candidates), for balls, capsules and boxes. It fails when the overflow
  path casts nothing and when the sorted path casts only the nearest entry.
- Measured in release on a 4-vCPU cloud host, head and main interleaved three times
  (`ci-logs/p4m/b6b2-r2-benches-237bcba.log`, at 237bcba1 against main e3c2c08c on the same
  city scene and volley):
  - on jobs with 4 workers, the path ballistics takes when the simulation has workers: 0.76 to
    0.82 ms, inside the 1.0 ms hard limit and over the 0.5 ms target;
  - serial, the path it takes with inline `SimJobs`: 1.61 to 2.34 ms at head against 2.01 to
    2.84 ms on main, so culling alone gives about 15 to 20% (review S3). The rest of the drop
    from about 24 ms is the new scene and the 4 workers; the old 50-wall scene is not like for
    like.
- **Over the hard limit by default.** The engine's default `SimJobs` is inline (the physics
  plugin inserts `SimJobs::new(0)`, and no runtime gives it workers yet), so a game that does
  not insert its own runs the serial batch at 1.6 to 2.3 ms. The budget is unchanged; the gap
  is filed as PHYS-43.
- The baseline file keeps its existing row; samples come from the reference runner.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-B.md P-PHYS-36. `bench_projectile_sweeps` on the reference runner, against the 0.5 ms target.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #713's B1 resolved by PHYS-43 and the VFX benches passing (`ci-logs/done-sweep/extra-b27-benches.log`); carry: `bench_projectile_sweeps` to VER-20; record `reviews/done-sweep/PHYS-36.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### PHYS-37 The character-pair collision policy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-25 | review |

**Goal.** A game chooses how its characters collide with each other, per pair. PHYS-25 PR B
keeps today's documented policy (solid on approach, soft on overlap, statics hard): a pawn no
longer squeezes past a pawn into a gap narrower than its width plus a skin on each side. Filed
by R93 of `reviews/phys25-prb-measurement-plan-review.md`. **Off the P3b → P4 gate**; physics
with gameplay.

**Scope.**
- A per-pair policy the game chooses: solid, pass-through (collision layers and `QueryFilter`,
  documented as already possible) or soft. It sits on the character or the game mode, not as a
  mover constant.
- The soft mode's anti-cheat attribution: who moved into whom, so ACHT-11's premise holds.
- Prediction parity: the client predicts the policy the server runs.
- Whether character pairs should take a smaller target than the static skin, which would win
  back the passing width PR B gave up.
- A setting only if one is wanted, declared in the owning `*.settings.ron` without `live: true`
  until the engine reads it.

**Done when.** A plan ruling first. Then each policy in a pinch beside a wall and in the crowd
rows, with 0 `Review` in the gameplay version, the client's prediction matching the server's,
and `cargo run -p xtask -- ci`.

**Plan ruling** (Decision Maker, 2026-12-25). The choice is per-character data, the softer of the two sides holds, and
the default is today's. A soft push is sideways only, half the overlap from each side, capped for all neighbours
together at 1.5 m/s. The filter does the work, so all-solid games pay one compare a pawn met. The server computes the
push, so it is credited in full and who walked into whom is not worked out; the validator does not change. The three
fields go with `NetMovementParams`; its schema hash moves once. **Refused:** a smaller skin between characters (soft
gives the width back). **No setting:** it is per-pawn data, with the `gameplay.move.contact_*` cvars. Out of scope:
lists of single pairs, push-strength params, mass, NPC avoidance.

**Built.**

- **`euc_physics`.** `CharacterContact` and `CharacterContacts` (`types.rs`) on `ColliderDesc`, `Collider` and the query
  snapshot, not in the state hash. `QueryFilter::as_character(contacts, soft_push_m)`: `passes` refuses a character the
  pair is not solid with, which covers the mover, casts, rays and overlaps. `depenetrate` applies `soft_push` once, first,
  and asks again only if it moved.
- **`euc_gameplay`.** `MovementParams::contact_group`, `contact_same` and `contact_other`, checked by `validate`;
  `MovementParams::pawn_filter` replaces the filters built by hand in movement, riding and warped moves. Ground, air,
  slide and swim moves are pushed; a tick's other moves are not. A change of params reaches the capsule on the next
  tick. `contact_clear(world, pawn)` tells when a pawn can be made solid again; it overlooks 2 mm, since soft pawns rest
  1 mm inside each other.
- **Networking.** The fields are in `NetMovementParams`, so a client and a server must be the same build. A led proxy
  (`euc_netcode` `lead.rs`) no longer stops at an own pawn it is not solid with.
- **Limits.** While soft pawns are inside each other a client's pose can be up to two ticks of push (5 cm) from the
  server's, less than solid pawns meeting have (6.6 cm, both head-on over a 100 ms round trip); they agree once apart. Solid pawns made so while inside each other are pushed apart by up to
  0.39 m a tick, which can be reviewed: make them soft first.
- **Tests.** `euc_physics` `tests/character_contacts.rs`: every pair of choices from both sides, head-on, parting, a wall,
  a head, 30 neighbours, shots. `rows_q9_crowds` runs each choice at 16 and 150 pawns in a corner: no gap to a wall is
  under the bar. `euc_gameplay` `tests/movement.rs`: `pawns_meet_as_their_params_say`. `euc_gameplay_net`
  `tests/contacts.rs`: two clients crossing at a 100 ms round trip under each choice, and a change crossed by a
  rollback, equal to the server's within 1 cm; `tests/anticheat.rs`: meeting, a wall and 16 in a corner under soft and
  walk-through with no movement review, and half a walk of extra speed among soft pawns still caught.
- **Cost.** All solid: the same queries a move in every `phys25_cost` scene, and `character_bench` within its noise of
  the code before. No position or replay golden moved; the two schema hashes pinned in `delta_bits.rs` did, as ruled.

Still open:
- The camera, the shoulder probe and foot IK's rays see every pawn, so pawns that overlap may pull the camera in or lift
  a foot. Seen in the code, not measured; for the camera and animation modules.

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): on the server a changed choice did not reach the
pawn's capsule, nor did a changed size, which was so before this WP; tests for both, for one pawn's change, for the led
proxy and for a soft pawn right over another; and the gameplay spec.

### PHYS-40 Ragdoll spawn velocities through `det::atan2`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | PHYS-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PHYS-05 done ruling (`reviews/done-sweep/batch20-ruling-b.md` B7).
`euc_animation/src/ragdoll.rs` computes `sin.atan2(d.w)` with the platform function, and that value
seeds the ragdoll bodies' angular velocities; a game may make ragdolls authoritative, so this path
must match across OSes. Use `euc_math::det::atan2`.

**Tests.** With strict mode on, fixed poses give golden-bit angular velocities.

**Spec.** [physics.md](../../modules/simulation/physics.md) (ragdolls).

**Built.** The ragdoll's drive angle is `2 · det::atan2(sin, w)`, so strict mode gives the same bits on every platform. Test: `euc_animation/tests/ragdoll_strict.rs` hashes the drive velocities of fixed poses in strict mode against a golden (the platform path gives another hash, so it discriminates).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row PHYS-40; record `reviews/done-sweep/PHYS-40.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PHYS-41 Precise query: the ball's cost and a production-path golden

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-34 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PHYS-34 done ruling (`reviews/done-sweep/batch22-ruling-b.md` B4), from its two
follow-ups.
- N8: the ball class went from 194 to 247 ns per query
  (`ci-logs/phys34/time-by-class-abac53d3.log`). Find why and bring it back to main's cost.
- N11: a second golden digest on the production paths, so later changes see any bit change in
  the precise query, not only on the paths as cut.

**Tests.** The ball's time per query is within main's before PHYS-34, logged; the production-path
digest is pinned.

**Built (review).** Batch 6b-2 (`plans/p4m-b6b-plan.md`).
- N11: `phys41_production_golden_quick` (500 queries per class, in the suite) and
  `phys41_production_golden` (10⁵, ignored, release) pin every bit of every result on the
  production paths, beside PHYS-34's digests on the paths as cut. Both pass in debug and
  release; the as-cut digests are unchanged.
- N8: the ball is not back to main's cost. Interleaved release runs of `phys34_time` at 2 × 10⁵
  queries (`ci-logs/p4m/phys41-ball-time-7b8823d.log`): head 173 to 205 ns a ball query, main
  before PHYS-34 (634bdde7) 144 to 147 ns; every other class but the 255-point hull is as fast
  or faster at head (a 40 m cuboid floor 520 to 586 ns against 1,291 to 1,325). Found so far:
  the lib tests' path hooks (`path_mutant`, `as_cut`, read under `cfg(test)`) cost the ball
  about 15 ns that a production build does not pay (compiled out, the ball measured 159 to 160
  ns against main's 144 to 146); callgrind counts head's ball query at 1,715 instructions
  against main's 2,575, with half the mispredicted branches, so the remaining wall time is not
  more work. Two changes went in that hold the goldens: a part's fixed points shrink from eight
  to three, a cuboid's corners made from its half extents as they are read (the round cuboid
  measures 475 to 513 ns, from about 500), and the hooks are read once per query into the
  frame. The gap is filed as PHYS-42.
- The gap is PHYS-34's, not this change's: the review timed `phys34_time` at this head and at
  main e3c2c08c (after PHYS-34) interleaved five times, ball medians 252 and 247 ns, within the
  host's noise (`reviews/p4m-b6b2-pr713-review.md`, check 1).
- N8 moves wholly to PHYS-42 (reviews/done-sweep/batch27-ruling-B.md C3).
- `phys34_time` times one class alone under `EUC_PHYS41_ONLY`.

**Spec.** [physics.md](../../modules/simulation/physics.md) (queries).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with `phys41_production_golden` run in release (`ci-logs/done-sweep/extra-b27-benches-2.log`); N8 moves wholly to PHYS-42 (C3); record `reviews/done-sweep/PHYS-41.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### PHYS-42 The precise ball query's wall time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-41 | done |

**Goal.** Filed by PHYS-41. A ball part's precise query measures 173 to 205 ns at PHYS-41's head
against 144 to 147 ns on main before PHYS-34, interleaved on one 4-vCPU cloud host
(`ci-logs/p4m/phys41-ball-time-7b8823d.log`), although callgrind counts a third fewer
instructions and half the mispredicts at head. About 15 ns is the lib tests' path hooks, which a
production build does not have. The gap came with PHYS-34 and is on main: PHYS-41's head and
main after PHYS-34 (e3c2c08c) measure the same (`reviews/p4m-b6b2-pr713-review.md`, check 1).
Measure the production build directly (a bench outside
`cfg(test)`, or the hooks behind a feature the timing run leaves off), find the rest (likely
stores and copies of the frame's inline points, or code layout), and bring the ball within
main's cost without moving either golden.

**Tests.** The ball's time per query against main's before PHYS-34, logged from a production
build; both goldens unchanged.

**Built.** One change, kept after three were measured; every log is in `ci-logs/p4m/`.
- **The production timing.** `faults::precise_time` (behind `test-faults`, which no shipped build
  turns on) times PHYS-34's ten classes, the cases moved into `local_frame/precise_time.rs` and
  shared with the lib test `phys34_time`. `tests/phys42_time.rs` calls it, so the lib is built
  without `cfg(test)` and the path hooks (`path_mutant`, `as_cut`) are constants, as in a game's
  build; the only hook left is the hull buffer's `test-faults` read, which a ball never reaches.
  Main before PHYS-34 (634bdde7) is timed the same way, with the same module and test copied in.
  Each run is interleaved, 2 × 10⁶ queries pinned to one CPU of a 4-vCPU cloud host, with load
  average and steal in its header.
- **The gap on a production build** (`phys42-ball-time-base-abc00ac-b.log`, 10 rounds): main
  before PHYS-34 185 to 324 ns (median 190), main abc00acb 195 to 279 ns (median 204), so about
  10 to 14 ns, not PHYS-41's 30 to 60 with the hooks compiled in. Callgrind
  (cache and branch simulation) counts main's ball query at about 1,470 instructions against
  pre-PHYS-34's 2,100 (which also allocates), with the same cache misses and fewer mispredicts;
  the frame is built in `Frame::new` and moved with a `memcpy`.
- **Tried, not kept: `Frame::new` inlined** (`#[inline(always)]`; `phys42-try-a-inline-frame.log`):
  medians 210 and 210 ns, no change.
- **Kept: room for three points inline.** A frame held room for eight part points, 192 bytes
  cleared and moved on every query though a ball has one point. It now holds three (a ball,
  capsule or triangle) and a shape with more (a cuboid's eight corners, a hull) takes the per-thread
  hull buffer, warm after the first query. Ball: 184 to 203 ns (median 188) against pre-PHYS-34's
  185 to 202 (median 190, `phys42-try-b-vs-pre34.log`, 12 rounds) and main's 193 to 211 (median
  198, `phys42-try-b-vs-main.log`). Every other class measures the same or faster than main
  (`phys42-try-b-all-classes.log`, 6 rounds, medians: a 2 m cuboid 548 against 572 ns, a 40 m
  floor 622 against 648, a 10-point hull 412 against 434).
  Re-timed at the committed change (ff3ca23e, built from a clean checkout of 180a64fb;
  `phys42-ball-time-ff3ca23.log`, 10 rounds): ball 183 to 199 ns (median 186) against
  pre-PHYS-34's 184 to 234 (median 186).
- **Tried, not kept: a frame sized 3 or 8 by the shape** (the GJK made generic over the inline
  room, one copy for each; `phys42-try-c-sized-frame.log`, `phys42-try-c-vs-pre34.log`): the ball
  at median 242 ns against main's 200, slower; the two copies laid the code out worse.
- **Goldens.** `phys34_golden` and `phys41_production_golden` (10⁵ queries a class, release) pass
  unchanged (`phys42-goldens-try-b.log`), as do their quick forms and `precise_alloc` in the suite.

**Spec.** [physics.md](../../modules/simulation/physics.md) (queries).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row PHYS-42; record `reviews/done-sweep/PHYS-42.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PHYS-43 Projectile sweeps within the hard limit by default

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-36 | done |

**Goal.** Filed by PHYS-36 (review B1 of `reviews/p4m-b6b2-pr713-review.md`). Ballistics sweeps
its batch on the simulation's jobs when `SimJobs` has workers, 0.76 to 0.82 ms with 4 on a
4-vCPU host, but the physics plugin's default `SimJobs` is inline and no runtime gives it
workers, so by default the batch runs serially at 1.6 to 2.3 ms, over the 1.0 ms hard limit
(`ci-logs/p4m/b6b2-r2-benches-237bcba.log`). Bring the default path within the limit: give the
simulation workers by default (a setting, declared in the owning `*.settings.ron`, sized from
the platform's cores), make the serial batch faster, or record a person's budget decision. If
the jobs path becomes the default, keep its buffers across ticks so a warm batch allocates
nothing beyond `out` (PHYS-03).

**Tests.** `bench_projectile_sweeps` on the path a default game takes, within the hard limit,
logged; the jobs and serial batches stay identical (`city_batches_match_on_jobs`,
`ballistics_jobs`).

**Spec.** [physics.md](../../modules/simulation/physics.md) (projectile sweeps, budgets).

**Built (review).** Batch 9 put the code in; batch 12 met the acceptance test with no further
change to the sweep (below). The rule was: `review` only with a quiet-host run, with the VER-15
host header showing low steal, in which the default path is under 1.0 ms in every round (review B2).
- **The setting.** `physics.sim_workers` (`physics.settings.ron`, Int 0 to 64, default 0, live,
  restart): 0 picks one fewer than the machine's cores, since the thread that starts a batch helps
  run it, at most 8 (none on one core, or where the count is unknown, as on wasm32); a number is
  that many. `PhysicsWorldDesc::sim_workers` reads it and `sim_job_workers()` resolves it.
  `PhysicsPlugin::install` inserts `SimJobs::new(desc.sim_job_workers())` when the world has no
  `SimJobs`, so ballistics takes `sweep_projectiles_on` by default. A game or harness that
  inserts its own (`TraversalHarness`, the animation tests) keeps it. It is read only when the
  plugin is installed, so it takes effect at the next start.
- **Buffers kept across ticks.** `sweep_projectiles_on` keeps the Morton order and the results in
  that order in thread-locals beside the serial batch's. It takes them out for the batch and puts
  them back after, so no borrow is held across the scope's wait, which may run another batch on the
  same thread (review S3, `nested_batches_on_one_pool`, which panicked before). It runs
  `JobSystem::parallel_chunks_mut` over the results, each job sweeping its own part;
  `batch_raycast` runs it over `out` itself. Neither allocates for its data, and since KERN-31
  the pool allocates nothing for the jobs or the scope either: a warm 2,000-item batch of 32 jobs
  makes 0 allocations at 0 and 3 workers (`tests/batch_jobs_alloc.rs`, its own binary with a
  counting allocator, which asserts 0; it allowed 65 before KERN-31).
- **Time.** `bench_projectile_sweeps` now runs the default path (`sim_job_workers()`). Six
  interleaved rounds against main's jobs path at 76ba3f30, measured with 4 workers on a 4-vCPU
  host before the count became one fewer than the cores
  (`ci-logs/p4m/phys43-benches-a9c3090.log`): head 1.022, 1.234, 0.925, 1.197, 1.095 and 1.089
  ms, five of six over 1.0 ms; main 0.97 to 1.39 ms; serial 2.3 to 3.5 ms. That log has no VER-15
  header, so the host's noise is not measured. **The hard limit is unmet.**
  Quiet-host rerun (batch 11, with KERN-31 in; `ci-logs/p4m/phys43-quiet-rerun-0d60fb6.log`):
  six interleaved rounds against main c85e1979, both on the default path with 3 workers on a
  4-vCPU host (family 6 model 207 stepping 2), steal 0.0% in every run, load 1.4: head 0.749,
  1.021, 0.873, 1.024, 0.914 and 0.903 ms, two of six over 1.0 ms; main 0.806 to 1.036 ms;
  serial 2.25 to 3.44 ms. The noise is not steal, and the limit is still unmet in every round, so
  the WP stays `doing`: a faster batch, or a person's budget decision.
- **Threads.** Every physics world now owns a pool of up to 8 threads, beside the client's
  `kernel.workers` pool and IO's decode pool: PHYS-44 (after KERN-15) shares one.
- **Within the limit (batch 12).** Main a0c4ccda (KERN-31 and PHYS-42 in), the default path with
  3 workers on a 4-vCPU host (family 6 model 207 stepping 2), no other process over 5% CPU, load
  0.3, steal 0.0 to 0.8% in every round: 24 rounds in two runs, **every one under 1.0 ms**, medians
  0.773 to 0.984 ms (`ci-logs/p4m/phys43-main-rounds-a0c4ccd.log` 0.773 to 0.981,
  `phys43-main-rounds-a0c4ccd-b.log` 0.774 to 0.984); serial 2.30 to 2.46 ms. The margin is thin
  (2% in the slowest round), so the reference-runner run (VER-20) is what settles it.
- **Where the serial time goes.** Rays 0.64 µs each, 2 cm balls 1.6 µs. A ball sweep has 2.1
  boxes from the tree, 1.0 left after the entry cull and 0.77 cast, nearly all of which hit; the
  sweeps that cast nothing take 0.32 µs and each cast about 1.6 µs, all of it parry's support-map
  shape cast. A faster serial batch means other cast arithmetic, so other results: not done, since
  the batch must equal main's.
- **Tried, not kept: the ball-box cast with both types known** (parry's
  `cast_shapes_support_map_support_map::<Ball, Cuboid>`, the same arithmetic without `dyn`): balls
  1.65 to 1.59 µs, too little to keep.
- **Worker counts.** `city_batches_match_on_jobs` and `projectile_fates_are_the_same_on_jobs`
  (`ballistics_jobs`) now run 0, 1, 3 and 13 workers against the serial batch; the sweep code is
  main's, so the results are main's. `the_plugin_keeps_an_explicit_worker_count`: `sim_workers` 5
  gives 5 workers, 0 gives one fewer than the cores (at most 8), and jobs a game or a dedicated
  server inserts before the plugin are kept.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): Carried to VER-20 (already there; reviews/done-sweep/batch33-ruling.md Q4). PHYS-43: `bench_projectile_sweeps` (`cargo test --release -p euc_physics --test projectiles -- --ignored --exact bench_projectile_sweeps --nocapture`) on the reference runner, on the default path, against the `sweep_projectiles` row (1.0 ms hard limit); the 4-vCPU host's slowest round was 0.984 ms.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 19, reviewed in `reviews/p4m-b11b-pr757-review.md` and `reviews/p4m-phys43-pr796-review.md` (CLEAR); carry: the reference-runner bench, already on VER-20 (Q4); record `reviews/done-sweep/PHYS-43.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### PHYS-44 Physics worlds share the process's job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-43, KERN-15 | done |

**Goal.** Filed by the PHYS-43 review (`reviews/p4m-b9-pr731-review.md`, S5).
`PhysicsPlugin::install` now spawns up to 8 OS threads per world (`SimJobs::new`) when the world
has no `SimJobs`: every test world, headless MCP session and server match. That is a second pool
beside the client's `kernel.workers` and IO's decode pool, so a client oversubscribes its cores,
and a process with many worlds has many pools. Take the process's pool where the app has one
(KERN-15), and give worlds without an app one shared pool rather than one each.

**Tests.** A windowed client with a physics world runs `kernel.workers` worker threads in all;
two physics worlds installed in one process without an app share one pool; results stay
identical at any worker count (`city_batches_match_on_jobs`).

**Spec.** [physics.md](../../modules/simulation/physics.md) (scene queries, budgets);
[runtime-kernel.md](../../modules/core/runtime-kernel.md).

**Built.** `PhysicsPlugin` gains `jobs` and `with_jobs(Arc<JobSystem>)`; `install` gives a world without `SimJobs` that pool, or else `SimJobs::shared(sim_job_workers())`, one pool for each worker count in the process, kept in a static list of weak handles so the pool goes with the last world that holds it. `SimJobs::of_app(&App)` takes the app's pool (KERN-15), and `Client::jobs`'s doc points a game's physics at `with_jobs`. Test: `tests/projectiles.rs` `physics_worlds_share_the_process_pool` (two worlds on one pool, another count on its own, the pool let go with its last world, a world on the app's pool); `city_batches_match_on_jobs` still holds. Not built: a windowed-client test that counts OS threads, since a client test has no window here; the pool identity with `App::shared_jobs` stands in for it, and KERN-15's `the_games_app_shares_the_clients_job_pool` shows the app's pool is the client's.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch46-ruling-b.md` B10; record `reviews/done-sweep/PHYS-44.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; #936 retro-read in B10; L8669, L8672; KERN-15 done in #952). Every dependency is `done`.

### PHYS-45 Physics calls `euc_math::det` for its transcendentals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VER-41 | done |

**Goal.** Filed by VER-41. `xtask check-det-math` refuses platform `f32`/`f64` transcendentals in
shared crates, and physics' are counted as pending in `engine/ci/det-math/allow.ron` because
VER-41 did not edit this module's crates. They are on the tick: the character controller's
`cos_max_slope` (`euc_physics/src/character.rs`, every pawn's ground check, so GAME-48's strict
movement hash still reads the platform's `cos`), a mover's `yaw` (`atan2`,
`euc_physics/src/query.rs`, read by riders), and four `powi(2)` in `euc_physics_format`'s edge
checks (`src/lib.rs`), which the cook and the runtime both run. Move each to `euc_math::det`
(`det::cos`, `det::atan2`; `powi(2)` becomes `x * x`, the same bits). With strict mode off the
results are bit-identical, so no golden moves; GAME-48's strict hash may, and is regenerated
with a note. Remove the three files' entries from the allow file.

**Tests.** `cargo run -p xtask -- check-det-math` passes with no physics entry in `pending`;
`cargo test -p euc_physics -p euc_physics_format -p euc_gameplay`.

**Spec.** [physics.md](../../modules/simulation/physics.md); VER-41 in
[verification](../ai-tooling/verification.md).

**Built.** The character controller's `cos_max_slope` calls `euc_math::det::cos`, a
mover's `yaw` calls `euc_math::det::atan2`, and `euc_physics_format`'s two edge checks write each
`powi(2)` as `d * d` (the same bits). The three files' `pending` entries are gone from
`engine/ci/det-math/allow.ron`. With strict mode off the results are bit-identical, so no golden
moved, GAME-48's strict movement hash included. Tests: `check-det-math` passes with no physics
entry; `cargo test -p euc_physics -p euc_physics_format -p euc_gameplay` pass.

allow.ron approval (p4-pr927) stands; its condition is met by the base ci (L23380).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` PHYS-45, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/PHYS-45.md`.

### PHYS-46 A deterministic app's physics runs on a pool in the app's mode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-44, KERN-41 | done |

**Goal.** Filed by KERN-41 (#938), from PHYS-44 (#936, 1dfb1325). `PhysicsPlugin::new()`
in an app that supplies no `SimJobs` gives the world `SimJobs::shared(physics.sim_workers)`, a
process pool in Normal mode, whatever the app's `job_mode`. A Deterministic app's physics then
runs on a Normal pool with no error, which is a determinism hazard. And when
`PhysicsPlugin::with_jobs` or `SimJobs::of_app` supplies the pool, `physics.sim_workers` is
ignored without a word.

**Scope.**
- `PhysicsPlugin::new()` in a Deterministic app either takes the app's pool
  (`SimJobs::of_app`) or refuses. The implementer chooses which one, and the test pins it.
- (batch46-ruling-b.md B10) Where `install` can see the app, `PhysicsPlugin::new()` in a Normal app takes the app's pool too, so a client that does not call `with_jobs` still runs one pool (PHYS-44's first test, which PHYS-44 met only through `with_jobs`).
- A `physics.sim_workers` that a supplied pool does not run is logged once, or refused.

**Done when.**
- A test installs `PhysicsPlugin::new()` in a Deterministic app and asserts that the world's
  physics runs in the app's job mode, or that the install is refused, whichever was chosen.
- A test covers the `physics.sim_workers` case as chosen.
- `cargo test -p euc_physics` and `cargo run -p xtask -- ci` pass.

**Spec.** [physics.md](../../modules/simulation/physics.md), PHYS-43, PHYS-44, KERN-15.

**Built.**
- **Chosen: the app's pool, and a refusal for a pool in another mode.**
  `PhysicsPlugin::install_in(app, world)` is the install that can see the app. A world without
  `SimJobs` runs on the pool `with_jobs` names, or else the app's own pool (`SimJobs::of_app`),
  never the process's shared pool, in a Normal app as in a Deterministic one (B10). The pool it
  gets, or one the world already holds, must run in the app's job mode. If it does not, the
  install is refused with the new `PhysicsError::JobModeMismatch { app, pool }` before the world
  changes, as `App::with_jobs` refuses a mismatched pool (KERN-41).
- `install(world)` keeps its behaviour for a world with no app, such as test worlds, cooks and
  tools: `with_jobs`, else `SimJobs::shared(physics.sim_workers)`. Its doc, the `jobs` field's,
  `SimJobs`' and `Client::jobs`' now send a game with an app to `install_in` (#981 review C2).
- **`physics.sim_workers` on a supplied pool: logged once per install (once per world).**
  `PhysicsPlugin::unrun_workers_note(pool)` gives the note when the setting names a count (not
  0, the default) that the pool does not run. `install` logs it with `tracing::warn!` once
  per install, so once per world, when it installs on a pool that `with_jobs`, `install_in` or
  the game supplied. The setting's help now says it sizes only the pool of a world with no app
  whose game supplies none. It is not
  refused: PHYS-44's test pins that a world given the app's pool runs on it, whatever its own
  count says.

**Tests.**
- `projectiles::physics_runs_on_the_apps_pool_in_the_apps_mode`:
  - `PhysicsPlugin::new()` installed with `install_in` in a Deterministic app runs on the app's
    pool, in Deterministic mode.
  - A Normal app's world takes the app's pool without `with_jobs`.
  - A Normal pool named by `with_jobs`, or already in the world, is refused for a
    Deterministic app with `JobModeMismatch`, and the refused install adds no resource.
  - A Deterministic pool for a Normal app is refused as `JobModeMismatch { app: Normal, pool:
    Deterministic }`, and an invalid description (`tick_hz` 5) as `InvalidDesc`, each leaving
    no resource behind (#981 review C1).
  - Mutation: with the mode check removed, the refusal assertion fails.
- `projectiles::a_sim_worker_count_a_supplied_pool_ignores_is_noted`: 6 asked on a pool of 3
  is noted; 0 and 3 are not.

**Still open.** `install(world)` still gives a world with no `SimJobs` the shared Normal pool,
whatever app the game runs, and does no mode check. The step ignores its jobs today, so nothing
differs yet. A backstop refusal where netcode's plugins already check the world's physics, and
a decision on requiring an app at the next API break, are filed as PHYS-47 (the backstop is
done there).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 21: MARK; record `reviews/done-sweep/PHYS-46.md`; built in #981 (f0cc145a); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### PHYS-47 Netcode refuses physics on a pool outside the app's job mode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PHYS-46 | done |

**Goal.** Filed by the #981 review of PHYS-46 (`reviews/p4m-pr981-review.md`, C4).
`PhysicsPlugin::install_in` refuses a pool in another job mode, but `install(world)` does no
check and, without `with_jobs`, gives the world the process's shared Normal pool. A game that
installs physics that way in a Deterministic app runs its physics jobs on a Normal pool with no
error. The step ignores its jobs today, so results do not differ yet; they will once a step
batch runs on jobs.

**Scope.** A backstop where netcode's plugins already check the world's physics
(`euc_netcode/src/plugin.rs`, the `PhysicsWorld` checks near lines 298, 547, 1210 and 1262):
refuse a world whose `SimJobs` pool does not run in the app's job mode, with an error that
names `install_in`. Then record a decision for a person on whether `PhysicsPlugin::install`
requires an app at the next API break.

**Tests.** A networked Deterministic app whose world was installed with `install(world)` on the
shared Normal pool is refused by the netcode plugin's check, naming `install_in`; one installed
with `install_in` passes.

**Spec.** [physics.md](../../modules/simulation/physics.md); PHYS-46; KERN-41.

**Built.** `NetcodeServerPlugin::install` and `NetcodeClientPlugin::install`
(`euc_netcode/src/plugin.rs`, `check_physics_jobs`) check, after the kernel's tick rate and
before adding the plugin, that the world's `SimJobs` pool runs in the app's job mode
(`app.shared_jobs().mode()`, the mode `install_in` checks). A world with no `SimJobs` counts as
Normal, the pool its step falls back to. Any mismatch is refused, a Deterministic pool in a
Normal app included, with an error that names both modes, says to rebuild the world with
physics on a pool in the app's mode, and names both ways to get one:
`PhysicsPlugin::install_in(app, world)`, and `PhysicsPlugin::with_jobs` where a host builds the
app (`DedicatedServerHost`, `NetClientLoop`). The check is in `install(app)`, not beside
`check_physics` in the plugins' constructors, because only `install` has the app; it only reads,
so a refused app is as it was. Adding the plugin with `App::add_plugin` directly skips it, as it
skips the tick-rate check: `install` is the documented path, and every engine caller uses it.

Test: `euc_netcode/tests/plugins.rs`
`netcode_refuses_physics_on_a_pool_outside_the_apps_job_mode`, on both the server and the
client:
- In a Deterministic app with two workers, a world installed with `install(world)` (the shared
  Normal pool) is refused, naming `install_in`, `with_jobs` and the Normal pool, and so is a world
  installed with `install_in` whose `SimJobs` was then removed. Neither app holds netcode's
  plugin after the refusal.
- The same with `install_in` passes, and so does `install(world)` in a Normal app.
- A Normal app whose world was given a Deterministic pool with `with_jobs` is refused.

Mutations, each failing the test: the check removed from either `install`; both checks moved
after `add_plugin`; refusing only in a Deterministic app.

**Still open (closed by NETC-56 and KERN-43, both done).** Netcode's own prediction steps ran on
Normal pools it made, not the world's (NETC-56). The headless hosts built their app after the
world, so a Deterministic host needed a second pool to pass the check (KERN-43). Since #1055,
prediction steps on the world's pool, and the hosts take the game's pool through the desc's
`jobs`; both were marked done in `reviews/done-sweep/sweep3-ruling.md`. KERN-49 (todo) makes a
host refuse a world on a different pool.

**Decision for a person: should `PhysicsPlugin::install` require an app at the next API
break?** Not decided here.
- (a) Keep `install(world)` for worlds with no app (tests, cooks, tools) and rely on
  `install_in` plus this netcode backstop. Nothing breaks; a single-player Deterministic game
  that never installs netcode can still run physics on the shared Normal pool unnoticed.
- (b) Make `install` take `&App` (today's `install_in`) and add `install_detached(world)` for
  worlds with no app. Every game and test call site changes once; the unchecked path is then
  named as such.
- (c) Keep both names, but have `install(world)` log a warning when it falls back to the shared
  pool. Nothing breaks, but a warning is easy to miss.

Delegated ruling: (b) with the host and backstop amendments, `reviews/p4m-pr986-review.md`; a
person records it as decided. The amendments: the hosts accept the pool (KERN-43) before or with
the rename, the netcode backstop stays after it, and `install_detached` keeps the shared-pool
fallback for app-less worlds only. Until then (a) holds.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 22: MARK (its Decision for a person stays open); record `reviews/done-sweep/PHYS-47.md`; built in #986 (f61dc70d); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. The Decision for a person stays open.

### PHYS-48 Two colliders flush at a seam, and the band without allocation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-31 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-c-ruling.md` (PHYS-31). PHYS-31's Scope named
D31's rows (two separate cuboid colliders flush at a seam and entered there,
`ci-logs/phys29-d31-entered-flush-pair.log`) among the rows that must pass. Its Built note leaves
them open: one collider's query cannot see its neighbour, so each collider pushes out of its own
nearest face, which at the seam can be sideways into the neighbour. PHYS-31's band also allocates
its part lists on the query path (`local_frame/band.rs`), so a band answer is outside the warm
allocation-free guarantee.

**Read first.** PHYS-31's Built note (the band, its `Not done here`); `euc_physics/src/local_frame/band.rs` (`solid_push`, `Solid`, `JOIN_TOL`); `query.rs` (`core_contact`, the handover and `hands_over`, `SceneQuery::contacts_local`); `character.rs` (`depenetrate`, its two phases and `StaticPushes`); `tests/composite_alloc.rs` and `faults::composite_queries` (how a no-allocation test is counted); D31's log `ci-logs/phys29-d31-entered-flush-pair.log` where it is kept.

**Change.** `band.rs` (its lists on a thread scratch; the union across colliders below); `query.rs` (`contacts_local` merges the inside-band answers of separate static colliders); `faults.rs` (`band_queries`, and a D31 row builder); `tests/band_alloc.rs`; `Cargo.toml` (the test binary); the physics spec's Implementation status and progress.

**API.** **Plan for review (the Scope asks for it before the code).** Where it lives: a scene-level union in `SceneQuery::contacts_local`, not the mover's loop. Every caller of the contact list (the mover's two depenetration phases today, any later one) then sees one push that clears the seam, and the mover keeps its one-contact-a-push loop and its crediting. How: while it gathers contacts, `contacts_local` keeps, for each static collider (not a character, not a kinematic mover) whose band answer found the capsule's core inside a solid (a cuboid, hull, their round forms, or a compound of them), that collider's pose and shape. When two or more did, it builds every such collider's solids in one query frame (world axes, the capsule's centre as origin, `f64`, as the band's frame), adds any other static solid within `JOIN_TOL` of the segment, and runs the band's `solid_push` over all of them: the axis that clears every one by the least travel, a collider the push would move the segment into joining the set. Their entries in the list become one entry with that push and depth, credited to the deepest collider (the lower handle on a tie), so sorting and the mover's crediting are unchanged. One collider inside, or a collider the band does not cover, keeps today's answer. Sheets (meshes and height fields) are left out of the union in this WP: their front-only rule is per sheet, and D31's rows are solids (sheets in the union are PHYS-50). Cost: nothing unless two band answers came back inside, which PHYS-29's M3 never saw in play; the colliders' solids come from the band's scratch, so it allocates nothing when warm. Determinism: the colliders are taken in handle order and every value is `f64` from the `f32` inputs with `+ − × ÷ sqrt`, as the band. **Allocations**: the band keeps its solids (their point, face and edge lists), sheets, axes and index lists on a per-thread scratch taken and put back around each answer, so a warm band answer allocates nothing; the whole-capsule query `core_contact` runs before it hands over is parry's and still allocates (665 allocations over the test's 15 queries), which is outside the band and left open (PHYS-49). **Approved** by delegated review (`reviews/p4-other-ai-prs-ruling.md` §6, PLAN APPROVED WITH CONDITIONS), with one more trigger (its condition 1): the union also runs when one static collider's band answer is inside and its push would carry the segment into another static solid, checked against the candidates `contacts_local` has already gathered by the plan's own join rule (within `JOIN_TOL`, or the push would move it into it). Inside answers are rare, so the cost stays near zero.

**Steps.**
- A depenetration across colliders: a capsule entered at a seam between separate colliders gets
  the push that clears every overlapping collider at once, never into a neighbour, as PHYS-31's
  band does for one compound's parts. The plan says where it lives (the mover's depenetration
  loop, or a scene-level union in `SceneQuery`) and goes to review before the code.
- The band takes its part lists from fixed or per-thread buffers, so a warm band answer
  allocates nothing.

**Tests.** D31's rows (both seam orientations, −1e-5 to −r/2, at 0 and 500 m): never through,
never into the neighbour, finite and deterministic. The allocation test reads 0 for a warm band
answer. PHYS-31's rows and pins are unchanged. From the plan's ruling (condition 2): a row where
the core is inside only one of the two colliders at the seam (both orientations, at 0 and
500 m); a three-collider corner (two seams meeting); a static/kinematic seam that keeps today's
answer (kinematic colliders are out of the union); and a pin that a single collider with no
neighbour gives PHYS-31's answer bit for bit.

**Settings.** None.

**Done when.** The tests above; `cargo test -p euc_physics`; `cargo run -p xtask -- ci`.

**Review.** Every PHYS-31 row and pin holds bit for bit; the union runs only with two or more inside answers, or one whose push would carry the segment into another static solid; the band's scratch is taken and put back on every path (no early return keeps it); no allocation on a warm band answer.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the core contact query); PHYS-31.

**Built so far (in progress).** The band's lists are on a per-thread scratch (`band.rs`: `Scratch`, `solid_of` writing over a kept `Solid`, `solid_push` and `sheet_push` on index lists), so a warm band answer allocates nothing: `tests/band_alloc.rs` (15 answers over a cuboid, a hull, a two-cuboid compound at its seam, a mesh and a height field, sunk 1e-5 m, 1 cm and r/2, 1 km out; `faults::band_queries`). `cargo test -p euc_physics --features test-faults` passes with every PHYS-31 row and pin unchanged. The whole-capsule query `core_contact` runs before handing over is parry's and still allocates (665 allocations over those 15 queries through `core_contact`); skipping it when the band will answer changes PHYS-24's and PHYS-30's paths, so it is filed as PHYS-49. The plan was approved with one more trigger (API above), so the WP is back in progress: the seam between separate colliders and D31's rows are next (`reviews/done-sweep/sweep8-ruling.md` row 6).

**Built (the seam).** `SceneQuery::contacts_local` asks again when a static collider has the core in it: `local_frame/band/seam.rs` takes the solids of every static collider about the capsule in one frame (the world's axes, its centre as origin, `f64`). For each that the core is in, whose own least push leads into something, the shortest of three ways out is taken:
- *Its own push, then the least one out of what that leads into.* Each keeps its own answer, and the mover finds the second when it looks again. A floor that ends at the face of a wall is left so.
- *The least push out of it alone that leads into nothing.*
- *The least push out of it and all that is in the way at once*, one entry in the list, the deepest one's. Two tiles of a floor are left so, by their top.

It differs from the plan, which had one push clear all that the core is in:
- *Only what is in the way joins.* A core sunk in both a floor and the foot of a wall is out of both by two short pushes; one axis that clears both is 3 m long. Something is in the way if it begins where the push ends, or if the core is in it there and goes deeper when it is pushed on, or is deeper in it than it was.
- *One push for all is not always the best.* As first built, a core at the foot of a thin wall beside a floor was pushed through the wall, and at the foot of a ramp under the ground. The review found it.
- *Flush is within 0.1 mm, not 1e-9 m.* 500 m out two boxes that meet are up to 0.03 mm apart by rounding, and a core can be in the gap, in neither of them.

The parts of a static batch are colliders of their own, though they share a handle. A character, a kinematic or dynamic neighbour, a sheet and what the band does not cover keep the answer they gave.

Of 20,000 places by the seams of 400 floors of 9 boxes and hulls, sizes and turns at random, half of them 500 m out, 15,628 were not left straight up before, and none is now. And of 12,000 places for each of these, after 8 ticks of standing still:

| Scene | Over 5 cm inside: before | Now | Inside now, out before | Out both ways, over 5 cm farther | Nearer |
|---|---|---|---|---|---|
| Wall beside a floor | 958 | 0 | 0 | 56 | 1,020 |
| Wall on a floor | 0 | 0 | 0 | 0 | 0 |
| Corner of a room | 1,361 | 59 | 43 | 371 | 1,725 |
| Stairs of flush boxes | 4,289 | 0 | 0 | 668 | 1,024 |
| Four boxes that overlap at random | 605 | 381 | 25 | 338 | 994 |
| Floor and a ramp | 239 | 0 | 0 | 0 | 2,162 |
| Floor of panels 6 cm thick | 0 | 0 | 0 | 0 | 2,973 |
| Wall beside a ceiling | 672 | 0 | 0 | 91 | 1,226 |

On stairs one that goes farther goes up on a step.

**Known limits.** Corners of a room where three pushes are needed, and boxes that overlap at random. In the strip where the borders of two boxes with round edges meet the core is in neither, and nothing joins; no shape that a game can give has them.

The answer for one collider, and for those that are not in each other's way, is the same bit for bit (`what_is_not_in_the_way_keeps_its_answer`), and so is every pin of the crate. It costs nothing until a core is inside something.

**Tests.** In `local_frame/band/seam.rs`: `two_flush_boxes_are_left_by_their_top` (D31's rows along x and z, sunk 1e-5 to 0.165 m, at 0 and 500 m, straight and turned), `a_push_into_the_next_box_takes_both`, `where_three_boxes_meet_the_top_is_left_too`, `a_wall_of_two_is_left_by_its_side`, `what_is_not_in_the_way_keeps_its_answer` (one box, a wall on a floor, a kinematic neighbour), `round_boxes_that_touch_are_left_by_their_top`, `parts_of_a_batch_are_left_together`, `floors_of_random_tiles_are_left_by_their_top`, `a_wall_beside_a_floor_is_not_gone_through`, `the_foot_of_a_ramp_is_left_upwards`, `stairs_are_left`, `a_character_is_not_taken_with_a_wall`; and `tests/band_alloc.rs`.

**Reviewed.** `reviews/phys48-ruling.md` (Decision Maker, 2026-12-27): approved with changes, all made. The scenes of the table are its own, counted again on the final code.

### PHYS-49 `core_contact` allocates nothing when the band will answer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-48 | done |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §6 (PHYS-48, condition 3a), at done sweep 8
(`reviews/done-sweep/sweep8-ruling.md`). Since PHYS-48 a warm band answer allocates nothing, but the
whole-capsule query `core_contact` runs before it hands over to the band is parry's and allocates:
665 allocations over `tests/band_alloc.rs`' 15 queries. A contact query that reaches the band is
therefore still outside the warm allocation-free guarantee.

**Scope.** Skip `core_contact` when the band will answer, or replace it with an allocation-free
path there, with PHYS-24's and PHYS-30's rows and pins held bit for bit.

**Built.** `core_contact` first looks for the handover alone (`local_frame/probe.rs`): the core
segment is queried with GJK, from parry's own start, and a segment inside the shape or within the
handover distance only notes it, where parry would go on to EPA, which allocates. If the band covers
the shape it answers; if not, the query is made again as before. A shape that is not flat-faced, and
one with the band switched off, is asked as it always was.

Of 3,000 places against each of nine shapes the band takes and two it does not, at 0 and 500 m, no
answer differs by a bit (`phys49_same.rs`; the band answers 7,105 of them). A warm scene of 18
contact queries allocates nothing (24 since PHYS-50).

**Known limits.** A flat-faced shape the band does not cover is queried twice when the core is inside
it. A box, a hull, their round forms, a triangle, a mesh, a height field and compounds of them are
all covered.

**Tests.** `band_alloc.rs` counts the whole query (`SceneQuery::contacts_local` through the band)
at 0 allocations when warm, one at a seam between two colliders among them; PHYS-24's, PHYS-30's and PHYS-31's rows and pins are unchanged.

**Done when.** The tests above; `cargo test -p euc_physics --features test-faults`;
`cargo run -p xtask -- ci`.

**Review.** Physics: every row and pin holds bit for bit; determinism across worker counts.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the core contact query); PHYS-48.

### PHYS-50 Seams between a solid and a sheet in the union

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-48 | done |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §6 (PHYS-48, condition 3b), at done sweep 8.
PHYS-48's union of separate static colliders at a seam leaves sheets (meshes and height fields)
out, since their front-only rule is per sheet. A building on a height field, or a cuboid against a
mesh floor, is the same seam, and each collider then pushes out of its own nearest face.

**Scope.** The union in `SceneQuery::contacts_local` takes a sheet beside solids: the push clears
the solids and leaves the sheet only by its front, never through it, as PHYS-31's band does for a
sheet alone.
The three ways of PHYS-48 are compared here too: a wall beside a terrain is not gone through.

**Built.** `local_frame/band/seam.rs` takes the meshes and height fields about the core beside the
solids, and compares PHYS-48's three ways out with them. A sheet is left only by a front of what is
crossed of it. A push leads into one if the core goes through a triangle of it from the front on its
way, or is deeper behind it at the end than it was. For this the whole capsule's way counts: a core
that is behind a mesh wall has no way back. Such a push is not taken where there is another.

One that ends in a sheet, or under a field, is no reason to go another way: the next look finds the
way out, as it always has. One push for both is taken only along a front of what the core is in, if
it clears both, leads into nothing and is no longer than the two.

Of 3,000 places in each of these, half of them 500 m out, all turned at random, after 8 ticks of
standing still, how many end more than 5 cm in a solid, under a floor or behind a mesh wall:

| Scene | Before | Now |
|---|---|---|
| Panel 10 to 50 cm thick against a mesh wall | 1,524 | 0 |
| The same 20 cm before it | 1,501 | 0 |
| Floor that ends at a mesh wall | 961 | 0 |
| Corner of a height field, a mesh wall and a wall | 150 | 0 |
| Block or wall beside, on or in a field or a mesh floor, level or sloped (10 scenes) | 0 | 0 |

From the nearer half of a wall on a sloped field 90 come out on its far side, and on a sloped mesh
73: the same ones as before. A block whose top is level with a floor is left by its top, where it was
left by its side and then the floor's.

With the scenes of the ruling, 3,000 places each, those that come out on the far side of a wall and
came out free on the near side before: none on slopes and beside closed mesh floors, 38 on a hilly
field and 47 on a hilly mesh. Of those in a closed mesh floor beside a level box none is left in it,
where 789 were.

A core in a sheet alone, or in a solid with nothing in the way, keeps its answer bit for bit. It
costs nothing until a core is in one of two or more that are about it. Then the slowest query takes
0.01 to 0.03 ms on cells of 1 m, 0.2 ms on bumps with cells of 10 cm and 0.75 ms with cells of 5 cm,
where it took 0.01, 0.08 and 0.25.

**Known limits.**
- After eight rounds, or where no way is left, the colliders keep their own answers, which may lead
  through.
- Triangles more than 1 m past the capsule are not seen.
- On hills some come out on the far side of a wall, as counted above.
- On ground that falls away through a wall the core is pushed out along the ground's front, it seems,
  and so through the wall: 240 of 3,000 on a sloped field and 281 on a sloped mesh, the same ones as
  before.
- A closed mesh slab 8 to 40 cm thick was left by its underside, as before, until PHYS-80.

**Tests.** D31's rows with a cuboid flush against a height field and against a mesh floor (both
orientations, −1e-5 to −r/2, at 0 and 500 m): never through, never into the neighbour, finite and
deterministic; PHYS-31's and PHYS-48's rows and pins unchanged.

**Done when.** The tests above; `cargo test -p euc_physics --features test-faults`;
`cargo run -p xtask -- ci`.

**Reviewed.** `reviews/phys50-ruling.md` (Decision Maker, 2026-12-27), with PHYS-49: approved with
changes, all made.

**Review.** Physics: a sheet is never left by its back; the union runs only on its trigger.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the core contact query); PHYS-31,
PHYS-48.

### PHYS-51 Insert a batch off the default origin without moving its tree

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-06b | review |

**Scope.** Filed by the delegated review that marked PHYS-06b (`reviews/done-sweep/sweep9-ruling.md`
row 7). Inserting a static batch into a world without a grid whose origin is not `(0, 0, 0)` moves
the batch's tree on insert, a cost in its parts; grid worlds and worlds at the default origin never
do. Make that insert cost what a default-origin insert costs (prepare against the world's origin,
or keep the batch's offset beside its tree), with `bench_cell_insert` run for a world off the
origin.

**Done when.** `insert_cost_does_not_grow_with_loaded_batches` has a case for a world without a
grid off the default origin and passes; `bench_cell_insert` off the origin is within the
0.5 ms row; `verify/baselines` unchanged; `cargo run -p xtask -- ci` passes.

**Spec.** [physics.md](../../modules/simulation/physics.md) (regions; Performance budgets).

**Built (review).** `PreparedStaticBatch::prepare_at(data, world_origin)` prepares a batch for
worlds without a grid at that origin, so its insert moves nothing; `prepare(data, None)` is the same
at `(0, 0, 0)`. A batch prepared for another origin still goes in by moving its tree, as before, and
then answers with coarser rounding, so peers that must agree prepare for the same origin. Handles do
not depend on the origin.

`bench_cell_insert` in release on a 4-core container: 0.0164 ms at the default origin, 0.0164 ms off
it when prepared for it, and 1.34 ms off it when prepared for `(0, 0, 0)` (row: 0.5 ms). The two
off-origin figures come from the ignored `cell_insert_off_the_default_origin`, which only prints;
`verify/baselines` is unchanged.

**Ruling.** `reviews/p4-followups-ruling.md`, point 4 (Decision Maker, 2026-12-21): the API and the moving fallback accepted.

**Tests.** `tests/static_batch.rs`: `insert_cost_does_not_grow_with_loaded_batches` has the
off-origin case, and `a_batch_prepared_for_a_far_origin_matches_loose_colliders`.

### PHYS-52 Moves at a seam allocate nothing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-06d | review |

**Scope.** Filed by `reviews/physics-vehicles-recut-ruling.md`, 1. Near a seam the character mover runs on a view merged
from the regions its reach touches, built for each move, so it allocates and costs about 2 µs more
than a move away from the seam (physics invariant 1). Keep the merged view for the tick or build it in
kept buffers. `tests/region_alloc.rs` counts a mover on a seam at 0 allocations when warm, and
`bench_region_moves` logs the new cost. Done before the P4 gate; nothing waits on it.

**Built.** As above, in kept buffers (`RegionParts::with_merged`).

- Each thread keeps one view. A move at a seam fills it with what its reach touches and empties it after, so it holds
  room between moves and no shapes. Keeping the view for the tick would have needed one per place and a rule for when it
  is out of date.
- The view has no hierarchy (`QueryTree::flat`): each query looks at every entry. The mover asks a tree once a move for
  what is near and works from that (PHYS-39), so building a hierarchy cost more than it saved. The mover sorts what it is
  given by handle, so no result changes.
- A query's `moves` is a sorted list (`BodyMoves`) in place of a map, which could not be filled again without
  allocating.
- **Tests.** `region_alloc` counts 30 moves along a seam, live and in a rewound view, with a walker of each region near: 0
  allocations when warm (270 with the view thrown away after each move). A unit test holds the view of 200 places, at a
  corner of four regions, to a tree with a hierarchy of the same entries.
- **Cost.** `bench_region_moves`, release, a shared cloud machine, three runs of the binary before and after in turn: 1,000 moves
  round the corner of four regions took 6.2 to 6.4 ms and take 5.4 to 5.6; the same in one region takes 4.6 to 4.8. So a
  move at a seam costs 0.8 µs more than one away from it, where it cost 1.6. Moves elsewhere cost the same.

**Review.** Approved (Decision Maker, 2026-12-25). 52,416 moves at a corner of four regions, live and rewound, were bit for
bit those of the view as it was built before.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the character mover; invariant 1); PHYS-06d.

### PHYS-53 Contacts across a split group, and joined clusters longer than the margin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-10c | done |

**Scope.** Filed by `reviews/phys06e-ruling.md`, 3. A group of touching bodies that fits no region's
core plus the 64 m margin is cut at the edge, and contacts between two dynamic bodies across the cut
are detected but not solved: a crate on a slab the other region holds sinks 0.20 m in 12 ticks and
through the slab in 120. A joined cluster longer than the margin is never cut, so its far bodies lose
the ground, which is copied only as far as core plus margin. PHYS-10's split leaves room to solve one
island across two regions; use it for both. Then `loads_across_a_cut_sink_and_recover_without_being_thrown`
becomes a test that loads across a cut stand as they do without regions, a joined chain longer than
the margin rests on the ground along its whole length, and results stay bit-identical on any worker
count. Until it is done no vehicle or destruction gate relies on a split group. PHYS-13b waits for it.
Also: of two touching bodies left asleep in different regions, one that is struck moves a tick into
the other before they are linked (`reviews/physics-vehicles-ruling-2.md`, A1).

**Spec.** [physics.md](../../modules/simulation/physics.md) ("The group rule" and its limits); PHYS-06e.

**As built.** Not as the scope says: no island is solved across two regions. The group is kept whole instead, whatever its
size, and the ground goes to it (`src/world/seams.rs`, `stretched`, `sync_far`). An island is one system of equations, so two regions
that solve it take turns or guess, on a frame each; one region gives what a world without regions gives. It also works on the
backend's step, which is the default, and joined clusters already worked so.
- *Which region.* The one with most of the group now, unless a member's home would have it at least 64 m less far out. So a long train
  that crosses region after region moves as a whole about once a region.
- *The ground.* 64 m squares for each region, of those its dynamic bodies are over past the margin, each with the tick it was last used
  (`Far`). When a square comes or goes, loose statics and batches are looked through, and only copies that are missing or not
  wanted change. A batch is copied as it is now, less the parts that are gone. A batch that comes later goes where squares are, too.
- *Squares stay* for 60 ticks or the rewind window, so a body on their edge does not make and drop copies, and a restore finds the
  ground that the contacts in its snapshot were with.
- *A body is given ground no further ahead than 64 m a tick,* however fast it is.
- *What is still cut* is a group over 3,500 m from its region's origin on x–z. `split_groups` counts those, and the texts say so.
- *What stands deep in another region.* A body was looked at for links only within 64 m of its region's edge, or with its own bounds
  over it. A chain that lies over the whole of a region met crates in the middle of it as copies that are only detected, and
  two slabs 100 m long could sink into each other over an edge, on both steps before this too. Now a body is looked at wherever one
  from outside its region reaches (`find_near`, `reached`). With no body that reaches so far nothing more is done.
- *A body that leaves.* A ball that touched a chain is in the chain's region. When it lost touch it was sent home, even when another part of
  the chain was about to hit it, and that hit was seen and not solved. A body about to leave is now linked with what it can meet where it is,
  and the groups are worked out again until nothing new is found (`find_partings`). So two bodies that meet are in one region, as the
  module says.
- *The struck sleeper* (A1). A cut left such pairs, and there is none now short of that limit. A body-state restore of one body
  alone can still leave a pair asleep in two regions. One that its caller strikes is awake before the step and is linked in it. One that a third body
  strikes is linked a tick later, as before, which is accepted.
- `PhysicsStats::far_squares` is new.

**Tests** (`tests/seams.rs`, on both steps). `a_group_past_the_margin_stays_whole`, `loads_on_a_group_past_the_margin_stand_as_without_regions`
(in place of the two that held the old limit), `a_chain_longer_than_the_margin_rests_on_the_ground_along_it` (on a loose floor and on batches),
`bodies_that_overlap_are_in_one_region` (fails without `find_partings`), `a_far_body_meets_what_is_deep_in_another_region` (fails without the second look), `loads_at_the_end_of_a_frame_stand` (a row 6.6 km long),
`a_far_part_of_a_chain_follows_changes_to_the_ground`, `copies_under_far_bodies_go_when_they_have_gone`, `a_group_past_a_frames_range_is_cut`,
`a_struck_slab_of_a_sleeping_row_moves_its_neighbour`, `groups_past_the_margin_are_deterministic` (workers, full snapshot),
`a_chain_past_the_margin_rewinds_and_steps_in_part` (in-house, bit for bit).

**Cost** (`bench_seam_train`, release, a shared cloud machine). A joined train 200 m long at 40 m/s along 2 km of cells of 1,000 static boxes,
on 256 m regions: a step is 0.132 ms in the middle, 0.117 with no regions, and the worst of 2,562 is 0.78 ms, 0.41 with none; on the
in-house step 0.377 and 0.374, worst 2.41 and 0.57. The worst are steps that copy a cell or move the train to its next region. From the review: a strip of
3,300 crates 330 m long takes 31.6 ms, 28.4 with no regions and 38.5 before this. Each time a square comes or goes the bounds of every loose static are
worked out: 6.7 ms with 40,000 of them. PHYS-13b, whose frozen debris is loose statics, mends that.

**Reviewed** by the Decision Maker, 2026-12-26 (`reviews/phys53-ruling.md`): the other way of doing it is accepted, and the package approved with
three changes, all made. Vehicle and destruction gates may rely on groups past the margin, up to 3,500 m from their region's origin.

### PHYS-54 A crossing copies only the handle maps it changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-06e | review |

**Scope.** What is left of finding 12 of `reviews/phys06e-ruling.md`. The engine's handle maps
(`HandleMaps`) are shared with the published queries, so the first body to cross in a tick copies
both route tables and the tables of the two regions, whose size grows with the world's bodies. With
6,064 bodies all of a step's transfers, the copy included, take about 0.12 ms. Keep the routes in
shared pages, so a crossing copies the pages it changes. `bench_seam_crossings` logs the cost, with a
row at 20,000 bodies, and `bench_region_queries` must not get slower.

**Built.** As above (`src/region.rs`, `ByHandle`).

- The route tables and each region's table are in pages of 128 handles. A copy shares every page until one of the two changes
  it, so a crossing copies the 3.5 KB pages its handles are in. The list of pages is still copied, eight bytes for each
  128 handles, which shows in a world of 100,000 bodies (37 µs for six crossings' maps, against 11 at 6,000).
- The static batches' map is shared whole, since a crossing changes none; it was copied batch by batch.
- What is still copied whole is the handles retired in the rewind window. Those grow with what crossed or was destroyed in the
  window, not with the world.
- **Cost.** `bench_seam_crossings` has a row at 20,000 bodies (`crossings_20k`), whose queries are taken after each step.
  All of a step's transfers, 6.5 bodies in the mean, timed on their own, release, a shared cloud machine, medians of
  two runs in turn: at 6,064 bodies from 64 and 67 µs to 32 and 33; at 20,066 from 139 and 140 µs to 31 and 32. So it
  is the same at 6,064 and at 20,066 bodies. A temporary timer took these; the bench prints whole steps. The row's whole step went from between 2.21 and 2.36 ms to between 2.13 and 2.19.
- `bench_region_queries` is not slower: over 20 rows, four runs of each binary in turn, the least times are × 0.99 to 1.01.

**Review.** Approved with two changes of wording, made (Decision Maker, 2026-12-25).

**Spec.** [physics.md](../../modules/simulation/physics.md) (world, regions and coordinates); PHYS-06e.

### PHYS-88 A query of the level alone

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PHYS-06b | review |


**Goal.** Code that moves bodies one after another and asks about the level between the moves does not pay for a new
tree of every body after each move.

**Read first.** Module spec: Queries. NETC-62, whose proxy lead is the first caller.

**Change.** `PhysicsWorld::query` is one snapshot of everything, built again after any change. Moving a body makes it
build the tree of all bodies that move. `query_statics` gives the static geometry alone: loose statics and batches, with or
without regions. It is kept until one of those changes, whatever the bodies do.

**API.** `PhysicsWorld::query_statics() -> Arc<SceneQuery>`. `PhysicsWorld::body_tree_builds() -> u64`, how many times
`query` has built the bodies' tree, so that a test can hold a loop to one build without timing it.

**Steps.** 1. The loose statics' tree, already kept apart, gets its own accessor. 2. The snapshot is kept beside it, by that
tree and the batch epoch. 3. On a grid, each region's own snapshot is a part, as in `grid_query`.

**Tests.** `static_batch.rs`, `the_statics_snapshot_leaves_out_bodies_and_outlives_their_moves`: loose statics and a batch,
without a grid and on one; the same hits as `query` with no body about; a body in front of a wall is not met; ten moves build
no tree; a removed wall and batch are gone from the next snapshot and stay in the one already held.

**Settings.** None.

**Done when.** The test passes and NETC-62 uses it.

**Built.** As above.

**Review.** Nothing in the step changes, and no result of `query` does.

## Module rules for implementers

1. Deterministic mode stays bit-identical across worker counts; every WP keeps the determinism tests.
2. rapier types never appear in the public API or in cooked formats.
3. Queries run on snapshots and never block the step.
4. No `unsafe`.
5. `euc_physics` never depends on `euc_physics_cook`; cooked data reaches it as `.mphys` bytes.

### PHYS-55 Exact ball sweeps and rays on large shapes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-27 | done |

**Goal.** Filed by `reviews/vehicles-cloth-ruling.md`, ruling 6. A vehicle's wheel sweeps and rays are
parry's, which lose precision with the size of the shape: 5 mm on a 200 m tilted box, missed sweeps on
an 8 km one, and PHYS-27 measured 1.5 cm and up to 31° on 200 m walls, meshes included. A game asks
for an exact ball or ray by name, and the wheels do.

**Read first.** PHYS-27; `ball_cast.rs`; `query.rs` (`raycast`, `sweep_local`) and
`query_regions.rs`; `tests/entry_points.rs`; `euc_vehicles`' `wheels.rs` (`contact`).

**Change.** `euc_physics`: new `src/ball_cast/ray.rs`; `ball_cast.rs`, `query.rs`, `query_regions.rs`,
`faults.rs`; `tests/entry_points.rs`, `region_queries.rs`, `region_alloc.rs`. `euc_vehicles`:
`src/wheels.rs`; `tests/wheels.rs`, `cornering.rs`, `drivetrain.rs`.

**API.**

```rust
impl SceneQuery {
    pub fn sweep_ball(&self, radius: f32, from: WorldPos, dir: Vec3, dist: f32,
                      filter: &QueryFilter) -> Option<SweepHit>;
    pub fn raycast_exact(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit>;
}
```

**Steps.**
1. `sweep_ball` is `sweep_projectile`'s ball for a direction and a length; `sweep_projectile` calls it.
2. A ray is not a ball of radius 0, because rounding would open the seam of two triangles. A triangle
   is met by the signs of its edges, which its neighbour computes to the same bits negated; a sign
   within rounding of 0 counts for both. A box and a hull are clipped by their planes; a ball, a
   capsule and a round form are their core with the ball sweep's radius.
3. Opt-in: `sweep`, `raycast` and all that use them (cameras, characters, netcode) are untouched.
4. A mesh or height field is walked only where the query passes its box, so a long query costs nothing
   beyond it.
5. The wheels use the two.

**Tests.** `tests/entry_points.rs`: `a_query_ball_and_ray_are_exact_on_a_large_surface` (the rows
PHYS-27 measured, with wheels' radii added: 0.1 mm and 0.1°, none missed),
`a_ball_and_a_ray_find_a_tilted_slab_of_any_size` (200 m and 8 km),
`plain_sweeps_and_rays_do_not_take_the_exact_path`, `an_exact_ray_reports_what_a_ray_reports` (eight
shapes, a cooked compound among them, 16,000 rays: the same distance, normal, feature, material and body as `raycast` on shapes 2 m
across; filters, bad input, a length of `f32::MAX`). `ball_cast::ray::tests`: a box, a hull and a
compound agree; `a_ray_into_a_rounded_shape_meets_its_surface` (8,000 rays at a round box and a round hull,
which no `ShapeRef` makes: within 1e-6 m, where parry is up to 0.1 mm off);
`no_ray_slips_between_triangles` (6,084 rays at the vertices and edges of an uneven mesh).
`region_queries.rs` compares 5,000 exact rays across four regions with one region's, and
`region_alloc.rs` counts both at 0 allocations when warm. `euc_vehicles`: the slope tests on a 20 m and
a 200 m box, and `a_rolling_wheel_corners_as_its_tyre_says` over a seam every 5 m.

**Settings.** None.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`, `xtask check-plan`, `check-deps`,
`check-server` and `cargo run -p xtask -- ci` pass, before the P4 gate. VEH-06's handling-feel check
waits for it.

**Review.** Nothing that did not ask for it takes the exact path. No allocation; only
`+ − × ÷ sqrt` and conversions. `src/narrow/` is untouched.

**Built.** As above. Measured on the rows of PHYS-27, worst of all cases:

| Query | Short of the face | Past it | Normal | Missed |
|---|---|---|---|---|
| `sweep_ball`, balls of 2 to 50 cm | 1e-7 m | 2.3e-6 m | 0.02° | 0 of 2,370 |
| `sweep`, the same | 3.4 cm | 5.1 cm | 62° | 15 of 2,370 |
| `raycast_exact` | 1e-7 m | 2.2e-6 m | 0.02° | 0 of 474 |
| `raycast` | 2e-7 m | 2.7e-6 m | 0.03° | 78 of 474, all on the height field |

- On a tilted box 200 m across both are within 4.3e-6 m; on one 8 km across within 1.6e-4 m, which is
  `f32` coordinates 4 km out.
- parry's `raycast` is already precise on a large box, hull and mesh. What it does wrong is slip through a
  height field on the line between two cells: the rows' rays run along such a line, and on the two turned
  fields nearly all fall through. A ray that crosses cells elsewhere is found (3,600 of 3,600). That is
  `raycast`'s own fault and is not changed here.
- A wheel's cost is in VEH-03's table. A projectile batch is not slower for the shared code
  (`bench_projectile_sweeps`: the same 1,578 hits).
- `sweep_projectile`'s hits are as they were: the walk of a mesh starts where the ball meets its box, and
  the first touch and its triangle do not depend on where a piece begins.
- The `test-faults` token `phys27` puts parry back under both, for the paired rows.

Limits: a cylinder, a cone or a compound with one is met as `sweep` and `raycast` meet it. Both queries
take `f32` coordinates from the world's or the region's origin, as every query does.

Still open:
- A chassis can catch on a seam of a tilted road, which is a fault of contacts and not of queries:
  closed by PHYS-57.
- `raycast` can fall through a height field between two cells (above), and so could `raycast_exact` on fields
  whose cells are not a power of two: both closed by PHYS-58.
- The wheel step on terrain is over its hard limits on this machine (VEH-03's table): VER-20.

**Review.** Read by delegated review (`reviews/exact-sweeps-midphase-ruling.md`, A): the code passes, and its
three findings are carried out.

**Spec.** [physics.md](../../modules/simulation/physics.md) (scene queries); PHYS-27.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### PHYS-56 A destructible batch is staged in pieces

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-13a | review |

**Scope.** Filed by `reviews/destruction-kernel-ruling.md`, B, ruling 3. The first part taken from a
batch replaces its whole backend compound with PHYS-13a's pieces on the tick: 0.13 ms in one region and
0.33 ms on a region edge for 5,000 parts, even prepared, against `bench_activate_chunks_40`'s 0.03 ms
target and 0.075 ms hard limit, which the first cut is held to as well. A batch marked destructible when it
is prepared goes in as its pieces from the start, so its first cut costs what a later one does, and wakes
only what is near the part. What the pieces add to the batch's insert is held to `bench_cell_insert`'s
row, and a batch not marked stays bit for bit as it is. Before DEST-04's gate.

**Built.** As above.

- **API.** `PreparedStaticBatch::destructible(self) -> Self` marks a batch, on any thread, and does
  `prepare_part_removal`'s work; `is_destructible()` tells. The mark is on the prepared batch and not in its bytes, so the
  handles are the same and the format does not change. Peers that must agree mark the same batches.
- A marked batch's compounds go in as their pieces, each on a fixed body of its own, in the world and in every region
  that holds a copy. The first cut then takes the path a later one does.
- A batch not marked takes the path it took. No golden moved.
- **Tests** (`tests/destruction_bulk.rs`, with and without a region edge): `a_destructible_batch_comes_and_goes` is new;
  `the_backend_loses_exactly_the_parts_taken`, `a_restore_brings_a_broken_batch_back` and
  `a_later_break_wakes_only_what_is_near` run marked too, the last from the first cut; and
  `any_order_of_calls_replays_and_leaves_queries_right` has three seeds more, marked.
- **Cost.** Release, a shared cloud machine beside other tests, medians of 15:

  | What | One region | On a region edge |
  |---|---|---|
  | A cell's first cut, prepared, not marked | 0.092 ms | 0.257 ms |
  | A cell's first cut, marked | 0.053 ms | 0.095 ms |
  | A later cut | 0.049 ms | 0.083 ms |

  The first cut of a marked batch is inside the 0.075 ms hard limit in one region, and over it on an edge, as a later one is:
  what is left is every cut's (PHYS-13a), judged on the reference machine. `bench_activate_chunks_40` now logs the marked
  first cut, not the unmarked one, against a later one, the slower.
- The insert of a marked batch of 5,000 parts takes 0.036 ms, against 0.016 ms for one not marked and the 0.2 ms row
  (`cell_insert_destructible`).

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): the budget row and its baseline name the marked
batch, two docs that said every insert adds one body, and `cooked_parts_can_be_taken` runs marked. The first cut on an edge
is a recorded miss here, not a pass; the row stays judged on the reference machine.

**Spec.** PHYS-13a; [physics.md](../../modules/simulation/physics.md) (Performance budgets).

### PHYS-57 A fast chassis catches on a tilted seam between slabs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-55, VEH-05 | done |

**Goal.** Filed by `reviews/exact-sweeps-midphase-ruling.md`, A, ruling 1. A fast body's speculative
contacts reach 0.5 m (`physics.ccd_swept_speed_mps` times a tick), and the solver takes each one for an
endless plane. On a road of slabs that slopes, a car's box 0.28 m above the surface so met the end of the next
slab, and fell from 37 to between 13 and 31 m/s in one tick, from 12 or more of 60 starts. The reach stays,
since it is what stops a fast body in front of a thin wall; a speculative contact that the body's motion
does not reach within the tick is dropped. Before VEH-06's traces are recorded.

**Read first.** The ruling; `world.rs` (`Hooks`, `insert_ready`, `advance`); the backend's
`modify_solver_contacts`.

**Change.** `euc_physics`: new `src/unreached.rs`; `world.rs`, `faults.rs`; new `tests/unreached.rs`;
`tests/regions.rs`. `euc_vehicles`: two tests in `tests/drivetrain.rs`.

**API.** None. The `test-faults` token `phys57` and `faults::set_unreached_kept` keep every contact, for
the paired rows.

**Steps.**
1. The colliders of a dynamic body whose `Ccd` is not `Off` ask for the backend's hook on solver contacts. A
   contact within the prediction distance (2 cm), which any body has, is never looked at.
2. A contact further off is dropped only when one direction proves that the two shapes stay more than
   the solver's allowed error (5 mm) apart for the whole tick: the path with gravity and applied force, the
   turn to first order, and a bound on what that leaves out and on rounding. A turn over 0.5 rad proves nothing.
3. GJK between the shape swept along its path and the other proposes the direction, and so do the two
   faces nearest to it. The proof is the engine's own arithmetic, so a poor direction can only keep a contact.
4. A contact whose own normal is that direction is a true plane between the two and stays. Resting, stacks
   and flat floors so keep the contacts they had.
5. Of a mesh, a compound or a height field, every part whose box holds the contact's point has to be proven,
   and then every part that the box swept by the other shape over the tick meets. The backend merges the contacts
   of triangles that face within 5 degrees of each other and keeps only the deepest of those over 2 cm off, so
   that one stands for others (finding 1 of `reviews/seams-handling-ruling.md`).
6. A kinematic body moves from its pose to its next one. Its velocity is the last tick's when the hook runs
   (finding 2), so one that starts, stops, or is held by `step_subset` would be proven with the wrong motion.

**Tests.** `tests/unreached.rs`: `a_fast_box_passes_over_every_seam` (the gate, 6,000 passes on each of five
kinds of road), `a_slab_may_be_kilometres_long`, `a_seam_on_a_region_edge_is_passed_too`,
`nothing_goes_deeper_into_a_wall_than_it_did`, `a_fast_box_goes_no_deeper_into_a_pole_than_it_did`,
`a_body_turned_aside_within_a_tick_is_hardly_ever_deeper`,
`two_fast_bodies_go_no_deeper_into_each_other_than_they_did` (each tick taken twice from one snapshot, with
the change and without), `stacks_are_bit_for_bit_what_they_were`, and the ignored `bench_unreached_contacts`.
From the ruling, paired the same way: `nothing_goes_deeper_into_ground_in_small_cells_than_it_did` (flat and rough
meshes and fields in cells of 0.25 and 0.5 m, 5 to 90 m/s), `a_ball_goes_no_deeper_into_a_kinematic_box_that_starts_or_stops`,
`a_ball_goes_no_deeper_into_a_box_that_a_subset_step_holds`, `a_body_turned_aside_within_a_tick_is_hardly_ever_deeper`
(A1's harness up to 29 m/s, and jointed pairs at 60 to 90), and the ignored
`a_body_turned_aside_at_60_to_90_mps_meets_the_reviews_bounds`, which fails.
`euc_vehicles`' `tests/drivetrain.rs`: `a_fast_chassis_passes_over_every_seam` in place of
`canary_a_fast_chassis_catches_on_a_tilted_seam`, and `a_climb_does_not_make_an_automatic_hunt` on slabs
100 m long.

**Settings.** None.

**Done when.** A car over two slabs laid end to end, level and tilted up to 20 degrees, at 20 to 80 m/s, at
several ride heights, from at least 60 starts each: none catches. The test of a car at 80 m/s into a 10 cm
pole passes. `cargo test -p euc_physics -p euc_vehicles`, `xtask check-plan`, `check-deps`, `check-server`
and `cargo run -p xtask -- ci` pass. PHYS-11 runs the same tests on the in-house backend.

**Review.** That the proof holds for the whole tick; the 1 cm bound of the paired tests and the thrown
bodies below; the changed golden. All ruled: `reviews/rays-kernel-seams-handling-ruling.md`, C. Reviewed once (`reviews/seams-handling-ruling.md`); steps 5 and 6 changed the proof after it and need
a fresh review.

**Built.** As above.

Passes caught, of 6,000 on each road (0, 3, 6, 12 and 20 degrees; 20, 36.7, 60 and 80 m/s; the box 2.1, 5, 10, 28
and 45 cm up; 60 starts):

| Road | Before | Now |
|---|---|---|
| Boxes | 1,888 | 0 |
| Hulls | 2,120 | 0 |
| Meshes | 1,083 | 0 |
| One static batch | 1,881 | 0 |
| Height fields | 1,591 | 0 |

- A whole car loses at most 0.125 m/s in a tick, which is the slope and its drag. The climbs come out on
  slabs of 100 m as on one slab (515.7 m the furthest).
- **Nothing tunnels that did not.** In a room of walls and a mesh, 23,040 body-ticks a row, the count more
  than 2 cm deep never rises (29, 58, 73, 123 as before, and 176 now 175). No body-tick is deeper up to
  29 m/s; at 60 and 90 m/s the worst is deeper by 5.0 and 5.6 mm. None is deeper into a pole at 20 to
  80 m/s, nor into another fast body.
- **Small cells (finding 1).** The first proof failed its paired test: on height fields, flat ones too, a body
  went up to 8.1 cm deeper in a tick at 29 to 90 m/s, and never over 5 mm on meshes. With every part in the swept box
  proven, none of 46,080 body-ticks is deeper at all. The test has one body to a world. With 24 in one,
  another body's dropped contact changes the order in which the backend solves, and moved a body that had lost none
  by 9 cm.
- **Kinematic bodies (finding 2).** On the first proof, already at 5 m/s, balls went up to 6.5 cm deeper into boxes that start, stop and
  turn back, and 5.5 cm into boxes a subset step holds; now none of 41,600 body-ticks each is deeper.
- **Bodies turned aside within the tick.** The proof takes the motion the body has when the tick starts. One that
  strikes something and is turned aside in that tick can meet a surface whose contact was dropped. With velocities set
  at random every 6 ticks, half the rooms with walls of boxes 4 cm thick and half with a mesh:

  | Speed, m/s | Body-ticks | Over 1 cm deeper | Worst | Through a wall, without and with |
  |---|---|---|---|---|
  | 3 to 29 | 100,800 | 0 | 1.2 mm | 1 and 1 |
  | 60 to 90 | 100,800 | 9 | 41 cm | 148 and 149 |
  | 60 to 90, jointed pairs | 100,800 | 2 | 3.1 cm | 61 and 61 |

  "Through" is the body's middle past the wall's far face. Over a million body-ticks a row, and with the middle past the
  inner face alone: 3 to 29 m/s 33 without and 34 with, 30 to 60 m/s 739 and 741, 60 to 90 m/s 1,618 and 1,634; deeper
  by over 1 cm by the change 2, 17 and 56, and by its absence 0, 3 and 39. So the backend alone lets fast bodies through a
  thin wall, and the change adds 1 %. In rooms of mesh none is deeper. 8 of the 9 start within 5 mm of a wall. Ruled:
  accepted (`reviews/rays-kernel-seams-handling-ruling.md`, C); the test holds it there, and PHYS-11 runs it with none
  allowed.
- **One golden changed:** `regions.rs::no_grid_world_is_unchanged`. Its pile has boxes, balls and capsules
  that fall past each other's edges faster than 1.2 m/s. The first contact dropped is in tick 15, between bodies 11
  and 12: 2.06 cm apart across a level normal, while one falls straight down at 2.45 m/s past the other. The
  test now runs twice: with the change off it still gives the old values, so nothing else moved.

Cost: in release the step's time is within noise of what it was (40 cars at 40 m/s: 0.093 to 0.091 ms on boxes,
0.141 to 0.142 on meshes, 0.148 to 0.146 on fields; a pile of 1,000: 1.47 to 1.48 ms). With every part in the
swept box asked, 40 cars over cells of 0.25 m take 20.8 to 21.0 ms on a mesh and 20.7 to 20.6 on a field, nearly all
of it the backend's own contacts. By instructions counted
over a whole run, `bench_seam_field_4k` is up 0.6 % and `bench_seam_line_2k` 0.7 %. No allocation.

Limits:
- A box less than 2 cm above the road has ordinary contacts, which stay (A2: it may wait for PHYS-09d, which has the gate). At 1 cm up to 7 of 60 starts are still
  caught on boxes (20 to 50 before) and about 15 on fields; one that slides on its belly is as it was. Seams
  between separate colliders are PHYS-09d's.
- A world with regions reads the fault switch on the threads that step them, so there only the environment
  variable compares before and after.
- A kinematic body that starts to move at speed has no contact beyond 2 cm in its first tick, unless the other body is
  fast: the backend looks ahead by the last tick's velocity. That is as it was before.

**Spec.** [physics.md](../../modules/simulation/physics.md) (Narrowphase, speculative contacts); VEH-03.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### PHYS-58 `raycast` misses height fields along cell lines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-55 | done |

**Goal.** Filed by `reviews/exact-sweeps-midphase-ruling.md`, A, ruling 2, and changed by
`reviews/height-field-rays-epa-ruling.md`, B. The backend's ray slips through a height field between two
cells or triangles (PHYS-55 measured it). Hitscan, lag compensation, line of sight, cover and movement use
these rays: every one of them meets the field there, by the exact ray in place of the backend's. Before
the P4 gate.

**Read first.** PHYS-55; `query.rs` (`ray_hit`, `cast_ray`), `rewind.rs` (`by_ray`), `query_regions.rs`,
`ball_cast.rs` (`pieces`) and `ball_cast/ray.rs`.

**Change.** `euc_physics`: `src/ball_cast/ray.rs`, `ball_cast.rs`, `query.rs`, `faults.rs`;
`tests/region_alloc.rs`; new `tests/height_field_rays.rs`.

**API.** None. The `test-faults` token `phys58` and `faults::set_exact_field_rays_off` bring the backend's ray
back, for the paired rows; `raycast_exact` stays exact.

**Steps.**
1. On a height field the exact ray replaces the backend's in `ray_hit`, for every ray. Every road goes
   through it: `raycast`, `raycast_all`, the batches, a projectile without a radius, rewound views, static
   batches and regions.
2. The exact ray walks a field's cells itself, wide enough to take the cells on both sides of a line,
   and leaves out those it passes above or below by their four heights. It asks the triangles whose
   corners neighbours share to the bit.
3. A ray that starts on the field's top and leaves it is not stopped where it starts, in any ray,
   `raycast_exact` included: a triangle met from below is passed over when the start is within a millionth of
   its largest coordinate (2 mm at 2 km) of the field, and no more under that triangle's plane.
   `RayHit::position` on a height field is worked out in `f64`, so a ray cast on from it does start there.

**Tests.** `tests/height_field_rays.rs`: `a_ray_at_a_line_between_cells_meets_the_field` (58,668 rays, up, down
and slanted, at the corners, sides and diagonals of six unturned fields: none missed, the same bits from
`raycast`, `raycast_all`, `batch_raycast` and `raycast_exact`, and a projectile there too; the backend's hits held
to the bar below, the exceptions listed), `every_kind_of_world_closes_the_lines` (a rewound view of a field that
stands and of one since taken away, the corner of four regions, a static batch),
`what_a_ray_hit_before_it_hits_still` (72,000 rays anywhere at the six fields, turned and not, and 4,000 among
other shapes, whose bits stay), `a_ricochet_is_not_stopped_where_it_starts` (65,538 on eight fields, turned, 2 km
out, from up to 600 m away and in a world of regions),
`a_start_on_the_field_is_one_within_two_millimetres_at_two_kilometres`,
`a_ray_at_the_border_of_two_tiles_meets_one` (level and sloped tiles, rays down and slanted, eight places out to
2 km), and the ignored `bench_height_field_rays`.
`ball_cast::ray::tests::a_height_field_by_cells_equals_every_triangle` (9,000 rays, fields with holes, cells of
7 mm to 80 m). `region_alloc.rs` counts it at 0 allocations when warm.

**Settings.** None.

**Done when.** Against the backend's hits: within 1e-4 m along the ray on clear hits (17 degrees or more off the
surface; nearer to it, 1e-4 m off the plane), from the same side, with the same `feature` and material,
every exception listed. A 100 m ray over terrain that hits nothing costs at most 5 µs.
`cargo test -p euc_physics -p euc_vehicles`, the movement, behaviour and netcode tests, `xtask check-plan`,
`check-deps`, `check-server` and `cargo run -p xtask -- ci` pass, before the P4 gate.

**Review.** That the walk's slack covers the `f32` corners; the rule for a start on the field.

**Built.** As above.

- The backend missed 5,602 of the 58,668 rays, up to 27 % on a field away from the origin whose cells are not a
  power of two. None is missed now.
- **`raycast_exact` missed some too, which PHYS-55 did not see.** Its rows and tests had fields whose corners
  come out the same from either cell. parry's `map_elements_in_local_aabb` works a cell's far side out from its
  near one, so on most other fields a gap of `f32` rounding was left before the next. The walk in step 2
  closes it. `sweep_ball` still asks parry for the triangles: a ball is wider than the gap.
- **What moved.** Of the 53,066 rays at lines that the backend hit, three are another hit now: one it let
  through a line and stopped 0.11 mm on by the inside of the hill, one it stopped 0.2 mm early on the triangle
  beside, on a field of 1 km, and one it let through a slope and stopped 10.6 m on by the next. Of 15,904 hits
  anywhere, clear ones are within 1e-4 m but for four on that field, turned, 1.1e-4 to 1.5e-4 m apart, 230 to
  290 m along the ray, where parry's `f32` is that coarse. No ray lost its hit. **No golden moved** in
  `euc_physics` or any crate below, so none was recorded again.
- **A start on the field.** parry stops about half of the ricochets at 0 m (30,298 of 65,538); none is now, by any
  ray. One meets the slope beside its own within 1 mm, from above, which is right.

Cost, release, a shared cloud machine at load 2.5, medians, a ray over 256 m of hills in cells of 1 m, by the backend's
ray and by the exact one in turn in one process:

| Ray | Backend's | Now | |
|---|---|---|---|
| 100 m, down into the hills, 87 % hit | 1.92 µs | 1.18 µs | × 0.61 |
| 100 m, level between them, 65 % hit | 3.66 µs | 1.89 µs | × 0.52 |
| 100 m, level just over them, 3 % hit | 5.91 µs | 2.79 µs | × 0.47 |
| 100 m, over them, none hit (at most 5 µs) | 5.72 µs | 2.72 µs | × 0.48 |
| 20 m, up from the ground, 8 % hit | 0.28 µs | 0.26 µs | × 0.94 |
| 20 m, straight down, all hit | 0.18 µs | 0.22 µs | × 1.27 |

The older ray rows have no height field. Ten paired runs against the binaries before this change:
`bench_region_rays_10k` × 0.98 to 0.99, `bench_region_projectiles_2k` × 1.01 to 1.03, `bench_rewind_rays` × 1.04,
serial × 0.96, `bench_rewind_rays_16` × 0.97, `bench_region_rewind_rays_500` × 0.97 to 1.02.

Limits:
- **Between two tiles**, each a collider of its own, `f32` puts the two sides of a border up to a rounding
  apart, and a ray at that gap slips through. Of 32,000 rays a row aimed at the border to the bit, and as many
  within 5 mm of it, over eight places out to 2 km:

  | Tiles | Slope | At the border | Within 5 mm |
  |---|---|---|---|
  | 64 m, at whole metres | level | 34 (0.1 %) | 0 |
  | 64 m, at whole metres | 0.35 | 0 | 0 |
  | 64 m, anywhere | level | 535 (1.7 %) | 0 |
  | 64 m, anywhere | 0.35 | 499 (1.6 %) | 0 |
  | 73.3 m, 50 cells | level | 9,674 (30 %) | 94 (0.3 %) |
  | 73.3 m, 50 cells | 0.35 | 8,880 (28 %) | 93 (0.3 %) |

  Only slanted rays slip at level tiles at whole metres, and none at sloped ones: the likely cause is the
  query tree, which tests a box without height in `f32`. Tiles whose size and place `f32` holds exactly are the way
  to have none. The backend's ray slips there as often: 143, 633 and 8,936 on sloped tiles and 124, 620 and
  9,678 on level ones, in the rows' order. PHYS-59 has closed it.
- A ray up from less than the 2 mm at 2 km under the surface passes through it, and whether a ray down from the
  surface itself meets it is unspecified; `raycast`'s API doc says both.
- Straight down over a short way costs 0.05 µs more than the backend's.
- A cylinder, a cone and a mesh are met as before; no slip was found on a mesh (PHYS-55's rows).

**Spec.** [physics.md](../../modules/simulation/physics.md) (scene queries); PHYS-55.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/rays-kernel-seams-handling-ruling.md`, E; on the full check at `0acf5ab3b` (pull request 1162), whose tree is main `142ea5fe1`. Every dependency is `done`.

### PHYS-59 Rays meet the border between two height fields

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-58 | review |

**Goal.** Filed by `reviews/rays-kernel-seams-handling-ruling.md`, B. Two height fields side by side are colliders of
their own, and `f32` can leave a gap of a rounding between them. With tiles of 73.3 m about 30 % of rays aimed at the
border slip through, straight down ones too, so a wheel's ray or a foot's probe that follows a border could lose
the ground for many ticks. The backend's ray slips as often (PHYS-58's table). Before the P4 gate. Tiles
whose size and place `f32` holds exactly, such as cells of 128 m sampled every metre, should not be touched by it.

**Read first.** PHYS-58; `ball_cast/ray.rs`, `ball_cast.rs` (`pieces`), `query.rs` (`ray_hit`).

**Change.** `euc_physics`: the exact ray, the query tree's box of a height field, `tests/height_field_rays.rs`.

**API.** None.

**Steps.**
1. A ray meets a field's outer edge up to 4e-7 of the largest coordinate past it, in that triangle's own
   plane. The edges of holes and the lines inside stay as they are.
2. The box of a height field in the query tree grows by the same on every axis, which mends level tiles.

**Tests.** The six rows of `a_ray_at_the_border_of_two_tiles_meets_one` with no slip; the same where four tiles meet,
across a region's edge, in a static batch and in a rewound view. Every ray query agrees to the bit. A ray 5 mm past
the outermost edge still misses. A ricochet at a border is not stopped where it starts.

**Settings.** None.

**Done when.** The tests pass, the bits of hits away from borders are unchanged, PHYS-58's cost rows are at most
1.03 times what they were, and `xtask check-plan`, `check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** That the grown edge cannot stop a ray that passes beside the whole terrain.

**Built.** As above.

- **The edge** (`ball_cast/ray.rs`). `lip` is 4e-7 of the field's largest coordinate: the greatest part of its place
  plus half its greatest extent. That is 0.05 mm at 128 m, 0.4 mm at 1 km and 0.8 mm at 2 km. The outermost
  triangles go on past the field's outer edge that far, each in its own plane. At a corner of the field a long thin
  cell's triangle would go on further, so a hit further out than `lip` is dropped.
- **The query tree's box** (`entry_box`) grows by `lip` and 1 mm, in the world, in rewound views, in static batches
  and when the origin moves. A level field's box has no height, and the tree tests it in `f32`, whose error grows with
  the ray's length: with `lip` alone, 342 of 40,000 rays from up to 1 km away slipped past tiles of 16 m. The box only
  picks which shapes are asked, so no hit moves. A `ColliderInfo`'s `min` and `max` are this box.
- **Ties.** On a border two tiles can both be met, at the same travel to the bit. `raycast` then gave the first
  region's and `raycast_all` the lower handle's; `raycast` now gives the lower handle's, as its API doc says.
  `raycast_all` also ordered handles by slot first, where `raycast` orders by generation first, so the two named different
  tiles once one had been taken away and made again. Both go by generation now.
- **Tests.** The six rows have no slip, with rays from up to 250 m aside and 200 m up; so do four tiles at a corner, a
  region's edge, a static batch and a rewound view, rays from up to 4 km away at level tiles of 16 m, and every query
  agrees to the bit, also at a tile made again. The same rays slipped
  through the backend's 163 to 9,592 times a row, of 64,000. A unit test walks fields with holes with and without
  a wide `lip`: every hit is the same to the bit, except those that lie past the outer edge, and none of those is
  further out than `lip`, or at a hole. Another finds the same as every triangle asked alone. No golden moved in `euc_physics`, `euc_vehicles`, or the movement, behaviour and
  netcode crates.
- **Cost.** PHYS-58's rows cost 3 to 4 % more: × 1.04, 1.03, 1.03, 1.04, 1.04 and 1.03 in the table's order (medians of
  21 runs of the binary before and after in turn). That is over the 1.03 asked for in three rows, by at most 0.08 µs on
  a 100 m ray and 0.01 µs on a 20 m one, and is accepted as an exception (Decision Maker). The first way, which
  asked in every cell whether it is on the edge, cost up to × 1.11. So the field is walked as PHYS-58 walks it, and only a
  ray that starts, or stops, off the field or at its edge looks at the edge as well.

Limits:
- A ray that passes beside the whole terrain by less than `lip` meets it. In 600,000 rays out to 3.3 km none was
  stopped further out (Decision Maker's probe).
- Where the border is a ridge, each tile's edge stands out over the other by up to `lip` times the slope, so a shot within
  a lip of the ridge can bounce twice: with slopes of 1 and -1 at 2 km, 3,708 of 4,000 shots within 0.5 mm of it, against
  156 before. With 0 and -0.5 none did. At a cliff's edge the hit can be the edge's underside, with `feature` 1.
- A ray within about 5 degrees of steep ground can still pass between two tiles: 2 of 630,000.
- In a world with regions the largest coordinate is from the region's origin.
- Tiles further apart than `lip`, because a game put them so, are not closed.
- `sweep_ball` and the solver's contacts are as they were: a ball is wider than the gap.

**Review.** Approved with four changes, all made (Decision Maker, 2026-12-25): the ties, the box's 1 mm, the test against
every triangle, and the limits above. The change of `raycast`'s tie rule is accepted as part of this package.

**Spec.** [physics.md](../../modules/simulation/physics.md) (scene queries); PHYS-58.

### PHYS-38 Hull vertex budget below six

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** `cook_convex` never returns a hull over `max_hull_vertices`. `check_budgets` accepts the
budget from 4 (`euc_physics_cook/src/lib.rs`:307), but `limit_vertices` (`convex.rs`:375) always
seeds up to six axis extremes (:383 to :395) and its first pass returns their hull whenever
`kept.len() >= limit` (:422), so a limit of 4 or 5 gives a hull of up to 6 and the cook returns
`Ok`. Either refuse `max_hull_vertices` below 8 in `check_budgets`, matching the setting's floor
(`physics.cook_max_hull_vertices` is `Int(min: 8, max: 255)`), or seed `limit_vertices` with no more
extremes than the limit. No in-tree caller passes below 8 (APIPE-15 clamps to 8 to 255); a direct
caller of the API can. Off the P3b → P4 gate. Filed by the PHYS-04 done ruling
(`reviews/done-sweep/conformance-ruling-1.md` C3).

**Tests.** `max_hull_vertices: 4` on a 3,000-vertex hull gives at most 4 vertices or
`CookError::Input`.

**Spec.** [physics.md](../../modules/simulation/physics.md) (collider cooking, PHYS-04).

**Built.** `check_budgets` refuses `max_hull_vertices` below 8 ("is not 8 to 255"), matching the setting's floor, since `limit_vertices` seeds up to six axis extremes. Test: `tests/cook.rs::a_vertex_budget_below_eight_is_refused_and_eight_holds` (a 3,000-vertex torus: limits 4 to 7 are `CookError::Input`, 8 gives at most 8 vertices).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row PHYS-38; record `reviews/done-sweep/PHYS-38.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PHYS-39 The mover's cost in crowds and at far origin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PHYS-25 | done |

**Goal.** PHYS-25 PR B's mover meets R84's cost bars in the crowd scenes and at far origin with
no named exception. Filed by R171 of `reviews/phys25-prb-measurement-plan-review.md`. P4 is the
first milestone with far-origin play. **Off the P3b → P4 gate**, and no later than the first
gate that runs 150 participants (P6) if its milestone moves.

**Scope.**
- Closed-form certified capsule–capsule distance and support lines, so a capsule neighbour is
  screened and placed without `bound_part` (capsules have no face lines today).
- The pose-resolution cost at far origin beyond R168's gate: stairs at 1,000 m, where the probe's
  descent starts off the skin by the riser axis's `f32` resolution.
- A re-bench to R84's bars that removes every R170(2) exception PHYS-25 lists. The stairs exception's trace by step and phase is `ci-logs/phys25-prb/stairs-trace-e8b846aa.log` (R180, R182(3)).
- Not PHYS-37 (R93's pair policy), though both touch capsule pairs; each names the other. Live
  origin moves (PHYS-06f) were dropped (PR 985) and PHYS-D1 rejects rebasing, so far origin is
  met in place.

**Read first.** The module spec's "The character mover" and PHYS-32, PHYS-34 and PHYS-35's
Implementation status; `character/mover.rs`; `local_frame/precise.rs`; `tests/phys25_cost.rs`
and `tests/support/phys25_scenes.rs`; `euc_verify_bots`'s `mover-cost` bin.

**Change.** `local_frame/precise.rs` (closed forms, a capsule's free line), `character/mover.rs`
(placement on bounds, the start pass's steep skip, the call's candidate cache, exact
shortcuts), `query.rs` (a box gather over a query tree), `faults.rs` (the `phys39` token), new
`character/phys39.rs` (tests), PHYS-32's golden tests, the module spec, `progress.md`.

**API.** None public. `MoverCounters` gains `bound_places` and `steep_skips`.

**Steps** (each decision made in the WP; none is left open).
1. Closed forms in the precise query on the mover's paths (`contact_at`, `contact_tuned`): a
   capsule or ball part, a compound's child included, by the core segments' closest points; a
   cuboid the core segment faces from one face region, by the distance along that face's axis.
   The witness is a convex combination of real points with positive weights, so PHYS-32's
   certificate (L, U, the normal's bound) is taken unchanged. Not on PHYS-31's band (the default
   query, `contact`), and not on the paths as G5's golden was cut.
2. A capsule or ball part gives one free line along the closed form's u, as a cuboid's face lines.
3. Placement on the t = 0 sample's bounds: an approached part above the level that R168's gate
   does not stop is placed where its support line meets the skin, rounded down to `f32`, when
   the sample's upper bound (`witness_rel`) reaches the level within the move and is at most
   skin + `STOP_EPS` there; otherwise detection's bounded queries run as before. Off under
   mutants 40 and 46 (the R168 pins compare them); mutant 47 drops the upper bound's test.
4. The probe's start pass skips a capsule or ball part whose core-to-core direction is under
   `cos_max_slope` by 0.02, the cores at least 0.1 m apart: its query would not be walkable.
5. Shortcuts that move no output: one line clearing an interval clears the envelope; the swept
   box made once per advance; a call's candidates gathered once for a box 0.5 m wider than the
   first advance's and filtered per advance with the BVH's own box test, in the BVH's order; the
   face lines kept in the part's line list.
6. A `test-faults` token, `phys39`, puts the mover back as PHYS-35 left it, for the pins, the
   goldens and the paired before-and-after bench.

**Tests.**
- `phys39_production_golden_quick` (in the suite) and `phys39_production_golden` (10⁵, ignored)
  pin the moved classes (cuboids, capsule, ball, round cuboid, compound children) and assert
  every other class's digest equals PHYS-41's. PHYS-34's and PHYS-41's goldens run with the
  `phys39` token and are unchanged.
- `character::phys39`: `one_line_clears_only_where_the_envelope_minimum_does` (50,000 random
  envelopes), `the_call_cache_gives_the_bvh_candidates` (4,800 boxes over every part kind at 0
  and 1,000 m), `placement_on_the_bounds_stops_at_the_skin` (R26's property paths; mutant 47
  stops short), `a_surely_steep_neighbour_is_never_walkable` (36,000 queries, 0 to 1,088 m).
- PHYS-32's bars, the support-line and face-line lower-bound tests and every mover row pass.

**Settings.** None. The margins are proof constants.

**Done when.** `phys25_cost` meets R84 at 0 m and at 1,000 m on x–z with no named exception, on
a host whose three load figures are under 1 (R167), with the shipped `mover-cost` bin's absolute
bars; the mover's rows pass; `cargo run -p xtask -- ci`. An absolute bar is judged only when today's controller's control row is within 15% of its reference (R181; `reviews/done-sweep/batch17-ruling-a.md` A1).

**Review.** That every closed form's witness is real points with positive weights; that bound
placement's gap is at or over the skin before its stop; that the steep skip's margin covers
the `f32` inputs; that the `phys39` token gives main's moves.

**Built.**
- Measured on one 4-core cloud host at load under 1, release, five runs a scene, paired with
  today's controller (`ci-logs/phys39/`). Before (the `phys39` token, same host and hour): six
  bars fail: the crowd of 16 at 0 m (mean 2.06×), at 1,000 m (mean 2.26×, p99 2.10×), stairs at
  1,000 m (mean 2.18×, p99 3.48×), and the replays of the crowd of 150 at 1,000 m (2.05×), the
  all-axes crowd (2.06×) and the open field at 0 m (2.13×, a spike). After, three runs in three:
  0 bars failed, no valve use, no named exception. Against today's, mean and p99: the crowd of
  16 at 0 m 1.61 to 1.64× and 1.54 to 1.66×, at 1,000 m 1.77 to 1.86× and 1.83 to 1.87×; the
  crowd of 150 at 0 m 1.29 to 1.32×, at 1,000 m 1.37 to 1.42×; stairs at 1,000 m 1.04 to 1.09×
  and 1.16 to 1.56×. The shipped `mover-cost`: 0 warm allocations in every scene and its
  absolute bars met.
- Today's wall ran 9.0 to 9.5 µs on this host against a 6.1 to 6.5 µs reference, so the open
  field's and wall's absolute bars (met: 4.6 and 9.0 to 9.6 µs) are not judged here (R181). Carried to VER-20 (sweep-all-c-ruling PHYS-39).
- Part-queries a pawn-tick: the crowd of 16 at 0 m 9.51 → 7.12, at 1,000 m 11.39 → 9.43 (its
  start pass 2.28 → 0.42), stairs at 1,000 m 8.01 → 6.12.
- Outputs: with the token every scene's feet and query counts equal main's. With PHYS-39 every
  non-crowd scene's feet are unchanged bit for bit; the crowds' feet move where bound placement
  and the steep skip change the call's samples.
- The crowd of 16 at 1,000 m is the closest bar, under 2× by 0.14 to 0.23. What is left there is
  the mover's work per query, not the number of queries; a later cut, if a gate needs one, is the
  part state and the frame built for each candidate.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the character mover), PHYS-25.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-c-ruling.md` row 18: MARK WITH CARRY (VER-20); built in #1011 (`5f06a5e0c`); retro read in the ruling (no review named #1011); absolute bars carried to VER-20; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"), and at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok"). Every dependency is `done`.

### PHYS-60 A walker climbs steps as high as its step height

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | — | review |

**Scope.** Found by GAME-69. With `step_height` 0.45 m, a 0.35 m radius capsule on flat ground is
stopped by a 0.25 m step at walking and at sprinting speed, and by a 0.2 m step at walking speed;
0.15 m is climbed. `step_up` moves the raised capsule only as far as the tick's movement, a few
centimetres, so its round foot meets the step's edge on a normal steeper than the slope limit and
the step is refused. Climb every step up to `step_height` at any speed, with the character suite's
goldens and the mover's cost bars judged again.

**Built.**

- **A step's edge is told from a steep face by what is further on** (`Ctx::on_a_step`, `src/character/mover.rs`). When
  the raised capsule comes down on something too steep, it goes on along the move until an edge there would hold the
  round foot at the slope limit (a few centimetres, 0.09 m at most for a 0.35 m capsule moving straight at it) and is
  lowered again. If it can walk on what it meets there, and that is no lower, the first landing is on a step's edge and
  the climb stands. A steep slope is as steep further on, so it stays closed, and a step over `step_height` stops the
  raised capsule.
- **The climb takes as many ticks as the pace asks.** The character never moves further in a tick than it asked to:
  the way further on is only looked at. On the ticks between, `MoveResult::grounded` is the step's edge with the normal
  of the ground further on, so a pawn does not start to fall. A character that stops part of the way up is not
  grounded, and slides back down the edge.
- **A step may be tried from an edge** as well as from walkable ground. A character in the air is moved with
  `step_height: 0.0`, as before.
- **`euc_gameplay`:** a pawn's velocity is no longer clipped by the edge it climbs, which stopped it dead at any step
  whose edge its round foot met steeply. The step is the last of `MoveResult::hits` when `stepped_up` is set.
- **A step over `step_height` is refused at every speed.** At a run the raised round foot used to go over the edge of one
  up to 0.13 m too high (0.58 m from 6.5 m/s). The height of what the capsule lands on is now checked, with 2 mm over, from the ground it
  stands on or, on the edge of a tread, from that edge.
- **Limits.** A move within 6 degrees of along the edge does not climb it; it slides along. The tick that meets the step
  may have too little of its way left to climb with, so it can be a slow one. A ledge must be about 8 cm deep to stand
  on; a shallower one is refused, and treads of about 0.2 m or less can still stop a runner on stairs as steep as the
  step height allows. A wall or steep slope with ledges inside these limits is climbed at any speed, as it was at a run.
- **Tests.** `tests/physics.rs`: `a_walker_climbs_every_step_up_to_its_step_height` (0.05 to 0.45 m at 0.3 to 15 m/s,
  straight and at up to 57 degrees, on the ground every tick and at most one slow tick; 0.47 to 0.6 m refused) and
  `a_walker_climbs_stairs_and_rails_but_no_steep_slope` (stairs of up to 0.45 m, 6 cm rails, slopes of 52, 60
  and 75 degrees). `euc_gameplay`'s `a_pawn_climbs_steps_up_to_its_step_height_and_keeps_moving`: crouched, walking and
  sprinting, each keeps at least 35 % of its speed at its slowest tick and ends within 0.35 m of where it would be on
  the flat.
- **Goldens.** None of the character suite's moved.
- **Cost** (`phys25_cost`, release, a shared cloud machine). On stairs the mover's mean goes from 7.06 to about 5.9 µs, as
  it no longer pushes at a step it cannot climb, and its p99 from 17 to 19 µs to 28 to 30 µs: a tick that climbs looks
  twice. That p99 was 1.2 to 1.6 times the older controller's and is 1.6 to 2.7 times over the runs, past the 2 times
  bar in most and under the 3 times valve in all. "Crowd of 16" is past 2 times in some runs too, before the change as
  after it. No other scene moved past its noise.

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): the step's height is measured from the edge a
character stands on, which steep stairs need; two steeper stairs in the test; and the limits and cost above. The stairs
p99 is accepted under the 3 times valve (R84(8)), with no cheaper way asked for. A step over `step_height` stays refused
at every speed.

**Spec.** [physics.md](../../modules/simulation/physics.md) (the character mover).

### PHYS-61 Static colliders wider than a region's margin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-06c | review |

**Scope.** Found by PHYS-06c's review. A static batch may reach 64 m past its region's core, so one
collider over 128 m wide whose middle is near a region's edge failed its whole cell at load
(`PreparedStaticBatch::prepare`), and nothing said so before the game ran. Give the cook the region
size and have it split a triangle mesh along the region's edges, or refuse a shape it cannot split
with the object's guid, so that no cooked cell fails for this.

**Built.**
- `build_static_colliders` takes the region size. A collider that fits its region is cooked as before,
  byte for byte. A triangle mesh that does not is cut along the region edges (`euc_world_cook`,
  `src/regions.rs`): every triangle over an edge is cut, a side two triangles share is cut at the
  same points in both, and each region's part is a mesh of its own, turned already, with the
  object's material, layer and tag and its triangles' own materials. Each part goes 5 mm past the
  edge, in the surface's own plane: physics measures it from its own region's origin in `f32`, so
  parts that only met could sit 0.1 mm apart and let a ray through.
- Any other shape that does not fit is refused with its object's guid: a box or a height field over
  128 m wide, or a compound with parts that far apart. Hulls are at most 20 m.
- `eucalyptus-cook world hlod` reads `physics.region_size_m` from the project's `config/physics.ron`
  (`physics_region_size_m`). A size that is not a whole number of leaf cells is refused once the world
  has a collider, since `grid_for` would refuse it at load.
- A cell that still fails at load names the region size there and says the world must be cooked again
  for it. A world cooked for another size whose colliders all fit loads as usual.
- `SEAM_MARGIN_M` and the largest region size are in `euc_physics_format`, which the cook and
  `euc_physics` share; the cook still links no physics engine.
- `scale_cooked_shape` refuses a scale that makes a hull or a triangle larger than physics takes,
  which also used to fail the cell at load.

**Where it differs.** The mesh's rotation is baked into a cut one, since physics measures a turned
mesh by its turned box, which can be 1.4 times too wide. The world file has no field for the region
size: it is the project's setting.

**Tests.** `regions.rs`: turned hills of 700 × 500 m over 256 m regions keep each material's area, and
no side but the rim and the cuts is on one triangle. `colliders.rs`: 300 m of ground on a region corner becomes four
parts, 120 m stays whole, a 128 m box is refused by guid. `streaming.rs`: turned ground over a corner
stops 570 rays on, beside and between the edges and holds four balls; 190,000 rays on and within 0.2 mm of the cuts all hit, with the ground at
seven places and with a side along a cut; a rotation 0.0009 off unit length cooks as physics reads
it; a world cooked for 2,048 m and
loaded with 1,024 m says so. `world_command.rs`: the project's setting reaches the cook.

**Still open.** A ball rolling over a cut crosses between two meshes, as it does between any two
colliders: physics' smoothing of a mesh's inner edges does not reach across. A cut object is several colliders
with one user tag, so code that takes "the" collider of an object gets one part of it. A world whose
leaf cells are over 2,816 m wide cannot cook a collider. A game that streams
colliders into a physics world with no regions has its wide meshes cut and its wide boxes refused
all the same.

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): neighbouring pieces overlap
at a cut, since rounding from each region's origin let rays through; rotations are normalised as
physics does, so cut ground lies where uncut ground would and what cooks also loads; `progress.md`
updated. Refusing wide shapes that are not meshes, with or without regions, is accepted.

**Done when.** `cargo test -p euc_world_cook -p euc_world_physics`; `cargo run -p xtask -- ci`.

### PHYS-62 Bodies in the far corners of a large region

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-06a | review |

**Scope.** Found by PHYS-06c's review. `RegionGrid::new` took a size up to 8,064 m, whose half plus the
margin is within `WorldPos::MAX_LOCAL_RANGE` (4,096 m) on each axis, but a body or a static batch is
refused further than that from the region's origin in a straight line. So a body in a corner of a
region over about 5.7 km was refused. A static batch is also copied into the regions it reaches, and
measured from each one's origin, so one at a corner was refused in regions over about 2.9 km. Either
measure the range by axis where a region's own frame is meant, or lower the largest size; the
setting's `max` follows.

**Built.** The largest size is `RegionGrid::MAX_SIZE_M`, 2,816 m, 22 leaf cells of 128 m, for
`RegionGrid::new`, `from_settings` and the setting. The origins of regions that meet at a corner are
then 3,982 m apart. Measuring by axis was not taken: it would keep region sizes nothing asks for, at
which positions round by up to 0.12 mm, more than the character mover's 0.1 mm (module spec, "World, regions and
coordinates"). A saved setting over 2,816 is clamped; code that passes a larger size gets
`PhysicsError::InvalidDesc`. The default, 2,048 m, is unchanged, so no hash or golden moves.

**Tests.** `regions.rs`: `bodies_reach_every_corner_of_the_widest_region` (made, moved to the margin,
restored and queried in each corner, 3,400 m up and down too) and `grid_refuses_bad_sizes`.
`static_batch.rs`: `a_batch_in_the_widest_regions_corner_goes_in`. `euc_world_physics`:
`every_corner_of_the_widest_region_has_its_floor`.

**Still open.** A batch whose own origin is far from its region's can still be out of range of a
neighbour, and is refused with `OutOfRegion`; the world cook's batches are measured from the
region's origin.

**Review.** Approved with changes, all made (Decision Maker, 2026-12-25): lowering the largest region
to 2,816 m is accepted over measuring by axis; the rounding figure corrected and `progress.md`
updated.

**Done when.** `cargo test -p euc_physics -p euc_world_physics`; `cargo run -p xtask -- ci`.

### PHYS-63 Joints break at the force they say on the backend's step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-10c | done |

**Scope.** Found by PHYS-10c's review. `break_joints` takes a joint's impulse from the backend and divides it by the tick, but the
impulse is that of the last substep only. So a joint holds about four times the newtons and newton metres that it was given, and on the backend a
`Distance` joint has no linear impulse to be read, and never breaks by force. Take the impulse times the substeps, and a
rope's too. This changes when things break in games that exist, once, so it comes before PHYS-11 turns the
in-house step on, with a line for games in the guide. The doc of `JointDesc::break_force` loses its warning.

**Tests.** `tests/joints.rs`: `joints_break_at_their_strength` on both steps, with a rope and a torque among them, at 1, 2, 4 and 8 substeps.

**As built.** `src/world/load.rs`. The impulses times the substeps were not enough. Before the backend solves a joint it takes out of each way that the joint holds what the
ways before it do already, and the impulse it tells is that of what is left: a welded arm with 98 N at half a metre told no torque, and a hinge at its limit told 3 N for 98.
So the ways are made again as the backend makes them, with the masses and the places of its bodies, and what they did together is summed: the push on the second body, and the
turn about where the joint is. Only joints that can break are looked at. It follows rapier3d 0.36's `joint_constraint_helper.rs`, so a new version of the backend means reading that
file again; the test below fails if it has changed. What it does not see:

- *When in a tick a blow falls*, for the backend keeps the last substep's impulse only, and that is taken for all of them. In the last one a blow counts as many times as there are
  substeps, before it hardly at all. Of 200 falls of 10 kg by 1 to 1.4 m onto a rope at four substeps half were told as 0.06 times what they were or less, and one in ten as four times. The in-house step sums
  them all. A steady load is told right.
- *The ways are of where the bodies are after the tick*, not before. For two bodies that turn at up to 4 rad/s the load is within some 3% on average at 60 ticks a second.

- *A body with an inertia of 0 about one or two axes* (`MassProps::Explicit` allows it), on a joint to a static or kinematic one. It can tell any torque, and breaks at nothing, as before.

A joint whose bodies sleep bears nothing, as on the in-house step. For games: `docs/games.md`, "Joints that break".

**Tests, as built.** The one above, with a weld, a hinge at its limit and a rope, all to 5%. `what_sleeps_does_not_break` on both steps. In `load.rs`: for 210 pairs of bodies on joints of seven kinds, thrown, driven and at their
limits, the load is what changes the second body's momentum and turning, to 4%, in each of 160 ticks.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

**Reviewed.** `reviews/phys63-ruling.md` (Decision Maker): approved, its changes made. Marked done by `reviews/phys69-ruling.md`.


### PHYS-64 A joint between two bodies that stand still stops the backend's step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-10c | done |

**Scope.** Found by PHYS-10c's review, in one of 200 random worlds on regions. The backend's solver panics at an `unreachable!()`
(rapier3d 0.36.1, `interaction_groups.rs`) when it is given a joint both of whose bodies it takes for fixed. The world is seed 75 of
`random_worlds_go_on` (`tests/joints_random.rs`) with both in-house switches off, the only one of seeds 0 to 599. That is the step
games use today, so a game can stop its server with it. Find which change makes such a joint (a body held, frozen or put in another region
while its other is static or kinematic) and keep it from the backend while it lasts.

**Tests.** The smallest world that does it, and `random_worlds_go_on` of `tests/joints_random.rs` on the backend's step too, as far as not stopping goes.

**As built.** It was a body held out of a step (`hold_body` and `hold_first_step`: what netcode predicts, and a vehicle that is not there yet; not `step_subset`'s, which are kinematic and hold), and it did more than panic. The backend turns a joint off with a body that is held and on again with one that is let go or put
in another region, in whatever order the bodies are listed. When the second came last, the joint was on with a body that was not there. The solver took what is in a place that is none
of its own for that body's: in the smallest world the other body left at 77 m/s, and with a static one beside it the solver stopped. Now every joint of a held body is off
for that step (`turn_off_held_joints`), and is given back after it as the backend had it.
A full snapshot has the holds in it (PHYS-66).

Seen and left: when a joint's first body is held in the first step of both bodies' lives, the second stands still for that one step.

**Tests, as built.** `tests/joints.rs`: `a_held_body_holds_nothing`, all 64 patterns of holding two joined bodies over three steps, on both steps, and
`a_body_held_as_it_goes_to_another_region_holds_nothing` and
`a_restore_ends_a_hold`. `tests/joints_random.rs`: `random_worlds_do_not_stop_the_backend`, 200 worlds in release and seed 75. Seeds 0 to 599 were run once by hand.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci --affected`.

**Reviewed.** `reviews/phys63-ruling.md` (Decision Maker): approved, its changes made. Marked done by `reviews/phys69-ruling.md`.


### PHYS-65 One big island over many cores, and the step on one core

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-10d | done |

**Scope.** Left by PHYS-10d. An island is solved by one core, so a heap of thousands of bodies that all touch gains nothing from more. Solve one of over 1,024 bodies by colour in
jobs, with no `unsafe`: each job works out its blocks' new speeds and one pass writes them. Then the step on one core, where contacts found and ragdolls' joints are
most of it.

**Gates.** 4,000 bodies in one island on four cores no slower than the backend's step. The goal for the city on one core is the backend's time too, 8.6 ms from 17.9. The same bits on 0, 1, 2 and 4 workers
for that island. Look at `Stepper::works` as well, which keeps a working memory for each share for good, as large as the largest island that had its place.

**As built.**
- *A big island in parts* (`src/solve/parts.rs`), not by colour as the scope says. An island of over 1,024 bodies without joints is halved along its longest side until no part has more than 512 bodies. In each pass the parts are solved
  side by side, then the contacts across parts on the calling thread, then each part's contacts with the ground, which keeps the last word. Each part has copies of what it reads and writes, so there is no `unsafe`,
  and a job is a few hundred contacts, where one of a colour would be a few dozen. The cut goes by where the bodies are alone, so the number of workers changes nothing.
- *An island with joints* is never cut. One with a ragdoll in a heap of thousands is solved by one core.
- *Passes that change little are left out.* An island with joints ends a substep's passes when one changes no speed in it by over 0.1 mm/s or 0.2 milliradians a second, but for one whose joints close loops: those creep to where they hold
  (`a_linkage_holds_a_load` trembled at 3 mm/s without that). It changes the bits, for the in-house step only. At five times as much, loaded arms on limits and loaded tables slept half as often (the ruling has the table).
- *The rest of one core's gain changes no bit*: what the solver works out for a joint, a contact or a patch is written in its place and not moved there, and each part of a compound is held to its own box before it is looked at.
- *Shares go out by size, the largest first.* So `Stepper::works` keeps for each place no more than the share of that rank has needed, and the largest island's memory is there once, not wherever that island has had its place.

**Tests.** `src/solve/tests/parts.rs`: a block of 1,100 bricks on two pieces of ground stands still in parts.
`tests/step.rs`, `a_big_block_is_the_same_on_any_number_of_cores`: such a block, struck apart, comes out bit for bit on 0, 1, 2 and 4 workers, and a heap that lies far from it does what it does without it. `tests/solve_alloc.rs`: nothing is allocated in parts either.
`tests/joints.rs`, `what_carries_a_load_on_joints_sleeps`, in release: of 60 loaded arms on limits and 60 loaded tables at least 22 and 23 sleep within 15 s.

**Cost.** Release, a cloud Xeon at 2.3 GHz with four cores, medians, ms a step, old and new built side by side and run by turns; the backend's own figure moves by 10% between runs.

| | Backend, one core | One core before | Now | Four cores before | Now |
|---|---|---|---|---|---|
| `bench_heap_step`, 4,000 boxes in one pit | 14.1 to 15.0 | 18.5 | 18.7 to 19.7 | 14.6 | 11.3 to 11.6 |
| `bench_heap_step`, 1,000 | 1.5 | 2.9 | 2.8 | 1.5 | 1.4 |
| `bench_city_step`, with ragdolls | 9.0 to 10.4 | 19.3 to 20.2 | 18.0 to 19.3 | 7.4 to 7.7 | 6.8 to 7.0 |
| The same without | 6.6 to 7.4 | 11.7 | 10.8 to 11.4 | 5.2 to 5.3 | 4.9 to 5.3 |

The city's rows were taken with the early end at 0.5 mm/s. At 0.1 mm/s, in an hour in which the machine was quicker: 17.3 to 17.5 with ragdolls on one core and 6.3 on four, for the backend's 8.4 to 8.5; without them 10.2 to 10.5 and 4.8 to 4.9, for 6.3 to 6.4.
`bench_city_step` times the city while it still settles, and there the early end wins nothing that can be measured. Over the 400 steps after its first 120 a step takes 15.8 ms, from 18.1, for the backend's 7.8; the early end is about 7% of that.

The gate for one island is met. This machine is slower than the one of PHYS-10d's figures, and the pit is another.

**Limits.** About half of loaded arms on limits and of loaded tables never sleep, with every pass too; the backend's do worse. A pit of 1,300 boxes sleeps later in parts than whole: half of 24 in 8.4 s for 7.1, the last in 39 s for 23.
The goal for the city on one core, the backend's time, is missed by nearly a factor of two: PHYS-72. No one thing is left that would win it: joints are 16% of the step, the closest points of two shapes 16%, contacts being solved 15%, and
the rest is spread thin. On four cores a big heap waits on one for two thirds of its step: pairs, islands, contacts across parts and what is copied in and out.

**Done when.** `cargo test -p euc_physics`; `cargo run -p xtask -- ci --affected`.

**Reviewed.** `reviews/phys65-phys66-ruling.md` (Decision Maker, 2026-12-26): approved with changes to a constant, a test and texts, all made. Parts in place of colours are accepted, and one core's time is PHYS-72's.

### PHYS-66 A full snapshot knows who is held

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-64 | done |

**Scope.** Found by PHYS-64's review. `PhysicsWorld::held`, the bodies that `hold_body` and `hold_first_step` keep out of the next step, is not in a full snapshot. One taken while a body is held
and restored after the hold has ended leaves that body still for good, on both steps. Put the holds, and those that ended with the last step (`rested`), into full snapshots and take them
from there on restore, with regions and without. Then `turn_off_held_joints` need not look whether a held body is off.
And, from `reviews/phys10e-ruling.md`: a body asleep on a joint that is gone hung after a body-state restore, on both steps, once a step had gone by since, and with regions at once, for the snapshot did not name the
joint's bodies. It is to name them, and wake them.

**Tests.** `tests/joints.rs`: hold, snapshot, step, restore, 60 steps: the body moves as in the world that went on. On both steps, with regions and without.

**Built.**
- *Who is held.* `held` and `rested` are in the world's `State` now, beside the bodies that they turn off, so a full snapshot has both, for each region its own. A hold that is only asked for (`hold_first_step`) is not in it: its entity has no body yet.
- *What slept on a joint.* A body-state snapshot names each joint that a sleeping body of it is on, whatever is at the other end: a static or the world too, which its list of joints leaves out. A restore wakes those whose joint is gone, on both steps, with regions and without.
  `MPSN` version 3 has them in its bytes. Versions 1 and 2, which worlds on the backend's step write, stay as they are to the byte and do not: what comes from such bytes hangs as before. Version 3 is laid out otherwise than PHYS-10e left it, under the same number; PHYS-11c fixed it.
  Netcode keeps its snapshots in memory.

**Tests.** `tests/joints.rs`: `a_restore_goes_back_into_a_hold`, to the same hash as the world that went on; `what_slept_on_a_joint_that_is_gone_falls_after_a_restore`, two weights under the world, a static, a static that goes, and a kinematic body.

**Done when.** `cargo test -p euc_physics -p euc_netcode`; `cargo run -p xtask -- ci --affected`.

**Reviewed.** `reviews/phys65-phys66-ruling.md` (Decision Maker, 2026-12-26): approved with changes to texts, all made.

### PHYS-67 What a restore costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-11c | done |

**Scope.** Found by PHYS-10e's review, as "bodies of the engine's own". It was thought that most of what a restore costs is the backend's: that it works out the mass properties in the world of each body that is moved.
Counted, that is an eighth of it for bodies that touch nothing, and a twentieth of it for those that touch. The rest was the engine's own, and this package takes that down. Bodies of the engine's own are PHYS-82a to 82d.

**Built.**
- What bodies touch and are joined by is found by one look at all pairs and joints, where there are at most 16 times as many as bodies, and body by body where there are more. A snapshot of all that moves searched for each collider before.
- Kept contacts come in the order that they are in, so each is looked for first where the last one was.
- Only what the rewind buffer records is asked whether a restore moved it. Two sets of all bodies were made for that before.
- Copies over a region's edge are gone through in the order of the bodies, and put where they belong at once. Only one that was made anew, or is of other colliders, goes the long way. What touches is noted anew only where it differs.
- A region's part of what is kept has its contacts where they are in the whole.

**Measured.** Milliseconds for 2,000 bodies taken and restored, in release, before and now by turns on a cloud machine, the middle of three runs. It was a quarter slower than when PHYS-72's table was made,
so the fifth column has what that would be there. It is worked out and not measured.

| | Before | Now | Share | On the machine of the table | Row |
|---|---|---|---|---|---|
| Apart | 0.38 | 0.19 | 0.49 | 0.15 | 0.1, hard 0.2: **missed**, at the hard limit on this machine, 0.19 to 0.23 |
| Stacks of four | 1.39 | 0.80 | 0.57 | 0.6 | 0.4: **missed** |
| The same over the corner of four regions | 6.3 | 2.3 | 0.37 | 1.8 | 1.5: **missed** |
| 64 of them there | 0.12 | 0.045 | 0.38 | 0.035 | |

On the backend's step, which keeps no contacts, these were 0.22, 0.26, 0.69 and 0.01. What is left is mostly memory and not work: half a kilobyte for each contact that is copied twice, and the backend's bodies, of which each has up to
three copies over a corner. The first can come down by a third if a point's roundness is left out where it has none, which may save a tenth. The second needs PHYS-82a to 82d. The three rows go there as they are.

**Tests.** `either_way_to_look_finds_the_same`: for all, a third and a twentieth of a heap's bodies, on no grid and over the corners of two, both ways give the same snapshot, the same world after a restore and the same nine ticks. So they do where between the two a body went and another took its slot, colliders were changed for others or added, and a joint was made.
The same loop was run once on the code before this package and on this: 216 hashes, of the snapshots, the worlds after the restore, and the ticks with what touched in them, are all equal.

**Reviewed.** `reviews/phys67-ruling.md` (Decision Maker, 2026-12-28): the split and the missed rows approved, with changes, all made.

**Done when.** `cargo test -p euc_physics -p euc_vehicles -p euc_netcode`; `cargo run -p xtask -- ci --affected`.

### What a restore spends (was PHYS-82)

Was "Bodies of the engine's own", and part of PHYS-67. Split by the Decision Maker (`reviews/phys82-ruling.md`): PHYS-82a, then PHYS-82d, then a new count, and only if that bears them out PHYS-82b and PHYS-82c.

**Counted** (2026-12-28, callgrind with a cache of 32 KB, a snapshot and a restore of 2,000 bodies, on the code of PHYS-67):

| Share of the instructions | Apart | In contact | Over a corner |
|---|---|---|---|
| Millions in all | 2.2 | 3.8 | 17.3 |
| The backend's: masses in the world, setting a pose, looking bodies up | 33% | 20% | 16% |
| Going over the bodies to take and to put them back, without the backend's part | 41% | 23% | 5% |
| Copying memory, nearly all of it kept contacts | 1% | 19% | 12% |
| Kept contacts and pairs, without the copying | 20% | 32% | 14% |
| Copies over the edges: finding, naming, settling and sorting them | none | none | 45% or so |

What bodies of the engine's own were hoped to save. Worked out, and not measured:

| | Apart | In contact | Over a corner |
|---|---|---|---|
| Masses in the world put off until the next step, and no lookups in the backend's sets | 33% | 20% | 16% |
| Bodies as plain arrays, a cache line or two for each and not a dozen: half of going over them | 20% | 11% | 2% |
| Patches without roundness, a third smaller | none | 6% | 4% |
| **Milliseconds now, on this machine and on the table's** | 0.19, 0.15 | 0.80, 0.6 | 2.3, 1.8 |
| **After all three** | 0.09, 0.07 | 0.50, 0.38 | 1.8, 1.4 |
| The row | 0.1 | 0.4 | 1.5 |

**It is not shown that any row can be met** (`reviews/phys82-ruling.md`, the Decision Maker's). The table takes instructions for time, but in contact copying is 19% of
the instructions and 78% of the writes that miss the last cache. The masses are put off and not saved: a rollback always steps next, and the benches stop before that.
Over a corner 6,000 of the 8,000 poses set are those of copies, for every body within 64 m of an edge has one on the other side, and none of the plan touches that.

**The rows** stay as they are and are missed: `bench_snapshot_restore` 0.1 ms and never over 0.2, `bench_snapshot_restore_in_contact` 0.4 ms, and 1.5 over the corner of four regions, for 2,000 bodies.
After the new count (PHYS-82d): 1.5 is met. 0.4 in contact is withdrawn as a gate, and its time must not get worse by more than a tenth without a ruling. 0.1 apart is a question of the budget for the owner; the Decision Maker's advice is to budget a restore with its first step instead (`reviews/phys82d-ruling.md`).

### PHYS-82a The order of first contacts, and smaller patches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-67 | done |

**Scope.** The order that a body's first contacts are solved in goes by the backend's handles, and a body that crosses into another region gets a new one: a heap over a corner that is restored before it has settled can go another way (`a_heap_on_a_corner_goes_back_closely`). That order is to go by the engine's handles, which stay when a body changes its region.
Kept patches are a third smaller where no point is round. Both change what the step keeps in `MPSN` version 3, so they land together and its number rises once.

**Tests.** The 150 heaps over a corner go back bit for bit, from before they have settled too, and so do the tries of `what_is_gone_is_left_out`; if some do not, the cause is named and it goes back to the Decision Maker.
No bit changes without a grid, and each golden that changes on one is listed. A patch with a round point goes back bit for bit, bytes with the old number are refused, and hostile ones never panic. `bench_city_step` and `bench_heap_step` are at most 2% slower, and no restore is slower.

**Built.** With regions, a body, collider or joint has a rank: the engine's handle, which it keeps from region to region, in the backend's user data (`rank_bits` in `src/world.rs`), with what stands still first. Pairs, which of two comes first, the bodies and joints of an island and the ground beside a contact are in order of their ranks. Without regions there is none, and the order is what it was.
That alone left most heaps apart. These were the causes, each found by comparing the first bits that differed, and all are gone:
1. *The order of pairs and bodies*, as the scope says.
2. *The order of joints*, which went by region's handles too.
3. *Groups at an edge* were gathered through all pairs that the tree had found, which a restore does not bring back. Now through those that touch, or whose contacts the last step looked for: a snapshot has those.
4. *Pairs that the tree still had*, though their boxes no longer met, were looked at in the world that went on and not in the restored one. With regions such a pair is dropped. Without them the same may be there in principle and is left as it was: none of 150 heaps that began otherwise turned went back otherwise.
5. *A joint to the world* had its anchor turned from region to region, and was rounded each time. The place itself is kept now.
6. *What a restore makes anew*, a body brought back from another region or a static's copy in a region made again, counted as changed, and woke what lay on it. Now it counts only if it was changed.

A round contact's radii and axes are kept beside the patches and only where there are any. What the step keeps has the number 3; 2 is refused with `SnapshotMismatch`.

**Measured.** 0 of 150 heaps over a corner go back otherwise, where all did, and 0 of 210 with the corner 1 and 3 m aside; 0 of 180 tries of `what_is_gone_is_left_out` there. No golden file changed, with regions or without.
Without regions every bit is as before: the state of each tick, hashed on the code before and on this, is the same for the city, a heap of 1,000 boxes, eight broken walls, and 20 heaps with joints that go back ten times each. Taken on the last commit that changes code.

Instructions of 12 steps, in millions:

| | Before | Now | |
|---|---|---|---|
| City, no regions | 1,994 | 2,001 | +0.3% |
| Heap of 1,000, no regions | 418 | 421 | +0.7% |
| City, regions of 2,048 m, a corner in its middle | 2,769 | 2,778 | +0.3% |
| City, regions of 64 m | 2,990 | 2,978 | -0.4% |
| Heap, regions of 2,048 m, a corner in its middle | 565.1 | 564.8 | -0.1% |
| Heap, regions of 32 m | 542.3 | 542.6 | +0.1% |

Restores on a quiet machine, the middle of twelve runs by turns, before and now: in contact 0.743 and 0.726 ms, over the corner 2.34 and 2.29, 64 of them 0.043 and 0.043, with a shortest run of 0.034 and 0.042. The three take 2.2% more instructions together and by an estimate 1% more cycles: less memory is copied, and more is done to it. Bodies apart take the same instructions as before, and were not timed.

**What moves together over an edge** was found from all pairs of the tree. From only those that touch, a heap at rest falls into many groups, of which each round of the search joined a few, and the heap's step took 46% more. Now each thing is asked once a tick (`Asked` in `src/world/seams.rs`), a round links all pairs that can meet and not only those that part, and the bodies near an edge are looked through by cells in height too.
Two things follow. A group may be larger, and stay where its lowest handle is or be cut where it was not. And one pair that parts anywhere links those found at every edge in that tick, so what happens at one edge may change which region a group at another goes to.
Over 600 ticks, before and now: the heap changes region 763 times and 763, all in the first 100 ticks, with regions of 2,048 m and of 32; the city with regions of 64 m 324 times and 331. No group was cut in any, and the most rounds in a tick were 22 and 22 for the heap and 2 and 2 for the city.

`bench_seam_step`, instructions of its steps on a grid, in millions, with a new row for a heap on an edge (`bench_seam_heap`):

| | Before | Now | |
|---|---|---|---|
| `field_4k` | 1,357 | 1,358 | +0.1% |
| `crossings` | 2,551 | 2,555 | +0.2% |
| `crossings_20k` | 203.7 | 204.5 | +0.4% |
| `sleeping_pile` | 91.2 | 89.4 | -1.9% |
| `line_2k` | 1,715 | 1,703 | -0.7% |
| `train` | 9,550 | 9,610 | +0.6% |
| `heap` | 670 | 635 | -5.2% |

The train took 2.6% more at first: its ground is made after its cars, and by rank it came second in each pair, where the solver cannot leave a body that stands still out. So a collider whose body is fixed when it is made ranks before all others. Freezing debris and thawing it leave its rank.

**Found on the way.** A piece broken out of a wall kept the wall's rank under its own, so that the order was a scrambled one, and towers of four pieces rocked for up to 1.75 s longer in 25 of 400 worlds (`pieces_that_land_on_each_other_sleep`). With the rank put right it is 0 of 400 with the edge where the test has it, 2 of 400 (up to 0.75 s) with a corner there, and the test is as it was.
`a_wall_in_the_middle_of_a_region_breaks_as_without_a_grid` holds the two worlds bit for bit equal, and fails with the fault put back. With the ranks shuffled in 20 ways, the same in both worlds, 35 of 400 towers are late without regions and 30 with them.

**Not here.** A collider whose shape or material was changed for another, with as many colliders as before, just before a restore brings its sleeping body back over an edge, does not wake what lies on it, which may hang in the air until something does. A collider put in place of another while its body is frozen ranks as still, so if the body is thawed, a snapshot taken, and the body teleported over an edge and brought back by a restore, the last bits may differ.

**Tests.** `tests/replay.rs`: `a_heap_on_a_corner_goes_back_bit_for_bit` (in place of `.._goes_back_closely`) with the corner in five places, `a_heap_in_a_region_goes_back_bit_for_bit` both ways, and `what_is_gone_is_left_out` over the corner too. `src/snapshot/by_hand.rs`: a patch with a round point and one without, and other numbers refused.

**Reviewed.** `reviews/phys82a-ruling.md` (Decision Maker, 2026-12-28): approved with five changes, all made. The step on a grid, which it asked for, showed the 46%.

**Done when.** `cargo test -p euc_physics -p euc_vehicles -p euc_netcode`, in release and debug; `cargo run -p xtask -- ci --affected`.

### PHYS-82d Fewer and cheaper copies over edges

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-82a | review |

**Scope.** Every moving body within `SEAM_MARGIN_M` (64 m) of an edge has a copy in the region beyond. Look first at copying one only where something there can be reached within the tick. The margin itself stays, for cooked statics depend on it.

**Tests.** Bits, touches and events are those of PHYS-82a, with fast bodies, large ones, joints and sleepers at an edge; if a bit must change it goes back to the Decision Maker. The restore over a corner takes 1.5 ms or less, and at least a quarter less than before to land at all. The city's step on a grid is no slower.
Then the new count: milliseconds, a restore with the first step after it, and a trial of bodies in plain arrays by itself, timed on 2,000.

**Built.** A moving body has a copy in another region only where one of the bodies simulated there can come near enough to it within the tick: where the boxes that hold each on its whole way meet (`find_seen` in `src/world/seams.rs`). They are found by cells, from each body that can leave its own region's core. `SEAM_MARGIN_M` is what it was, and so is what a kinematic or a static body gets.
Two things are looked for farther, by the distance and the margin:
- *A fast body that is swept against loose ones* (`Ccd::Swept`, and as fast as `physics.ccd_swept_speed_mps`) *and a loose body's sensor*, or its own sensor and any loose body. Only while there is such a body near an edge. A ball that a heavy one strikes goes farther in that tick than it was on its way to, and may pass the sensor whole.
- *A pair that touched when its copy goes* is looked at once more, so that its end is told in that tick.

A body that is put somewhere can be anywhere in the same tick, far past an edge or far inside. Two rules see to that:
- One that has just been put in another region, and reaches farther past the edge there than the nearest body that was left out, has a copy for that tick in every region within the margin.
- What a tick moves from outside every edge's reach, such as a group that comes along with one of its members, is looked at with the rest.

Fewer copies also come and go more often, and that alone rouses nothing that all the copies would have left alone:
- The new copy of a body that sleeps does not wake a sleeper beside it (`SLEEPS`, a mark on the copy). Any other copy rouses what it touches or leaves, though it lies still itself.
- A copy that goes while its body is still within the margin rouses what it touched, but does not have it wait to sleep all over again (`RegionSeam::parted`). A body that was disabled or whose colliders changed wakes it as before.

The backend's step (`EUC_PHYSICS_STEP=backend`) keeps every copy, as before: what it works out goes by which bodies are there, touched or not. So the savings are those of the engine's own step only.

A restore over an edge also merges what it knows of touches in one pass, and makes room before it fills its lists.

**What changes.** But for five mended faults the state of every tick, and what is told, is the same as before. Comparing the two codes in random worlds round a corner (balls, boxes, bars, joints, sensors, sleepers, a row cut at the edges, restores of a part) showed those faults, which the many copies had made. Each can change a bit or an event against PHYS-82a, and how often it does in a game was not counted:
1. *Copies counted as ground.* A loose body beside another region's copy was held to stand on something that does not move, so a contact at an edge of real ground could be left out or turned. Seen only where a row too long for any region is cut at the edges.
2. *A copy whose body changed its region* was made anew. What lay beside it was roused and lost what its contacts had pushed with. The copy is pointed at the body's new place instead.
3. *Ends of touches* were told a tick late or never after a restore of a part of the bodies. They are told as in the world that was never taken back.
4. *A fast body that is not swept against loose ones* was swept against their copies, and told of a loose sensor beyond the edge that it would not have been told of within its region.
5. *The new copy of a sleeping body* woke a sleeper beside it. It no longer does.

**Measured.** Old and new in about 980 random worlds of 260 to 300 ticks with restores in them, the old copies with every mend but 3: all but one end in the same state, and that one differs from a restore of a part on, in a row that is cut at the edges, by mend 3. A few more differ in an event; those looked into were ends that the old code told late or not at all. None of these worlds has a body that is swept against loose ones (`Ccd::Swept`); the tests have. Copies are a third of what they were in them, and 10 for 12,954 in the city on regions of 64 m.

Instructions, in millions, of 30 steps of the city, before with all copies and mend 2, and of the steps of `bench_seam_step` on a grid, before on PHYS-82a's code:

| | Before | Now | |
|---|---|---|---|
| City, regions of 64 m | 7,694 | 5,097 | -34% |
| City, regions of 256 m | 6,589 | 5,067 | -23% |
| `field_4k` | 1,358 | 1,361 | +0.2% |
| `crossings` | 2,555 | 2,449 | -4.1% |
| `sleeping_pile` | 89.4 | 84.3 | -5.7% |
| `line_2k` | 1,703 | 1,702 | -0.1% |
| `heap` | 635 | 633 | -0.3% |
| `train`, the whole program without the hashing of its hulls | 20,492 | 20,504 | +0.1% |
| `pickups`, regions of 2,048 m | 1,011 | 838 | -17% |
| `pickups`, regions of 64 m | 1,369 | 855 | -38% |
| `pickups_and_20_swept`, regions of 2,048 m | 1,017 | 1,000 | -1.7% |
| `pickups_and_20_swept`, regions of 64 m | 1,552 | 1,182 | -24% |

`pickups` is new: 2,000 loose boxes over a corner, each with a sensor round it.

Restores by turns on a quiet machine, the middle of three runs of 40, in milliseconds:

| | Before | Now |
|---|---|---|
| 2,000 bodies in contact over the corner | 2.06 | 1.24 |
| 64 of them | 0.042 | 0.029 |
| 2,000 in contact, no regions | 0.63 | 0.65 |
| 2,000 apart, no regions | 0.20 | 0.19 |

The row of 1.5 ms over the corner is met on this machine.

**The new count**, made before the last mends (the restores above are later), on 2,000 bodies, in milliseconds, as a game pays it: a restore, and the first step after it. It leaves out taking the snapshot, which the benches above count.

| | Restore | Restore and step | The restore's share |
|---|---|---|---|
| Apart | 0.14 | 1.26 | 11% |
| In contact | 0.38 | 4.9 | 8% |
| Over a corner, before | 2.1 | 11.2 | 19% |
| Over a corner, now | 1.1 | 6.4 | 17% |

A trial of bodies as plain arrays by itself, 120 bytes each: 2,000 are taken out in 0.022 ms and put back in 0.009, or 0.025 and 0.020 with the cache emptied before each. So at the very most, bodies of the engine's own save 0.13 of the 1.26 ms apart and no more in contact, 10% and 3%: under the 30% that PHYS-82b waits for.

**Tests added.** In `tests/seams.rs`, each but the first two and the last failing with the one thing undone that it names:
- `fewer_copies_change_nothing` runs the same corner with every copy and with these (`faults::set_all_copies`) and compares each tick's state and events, with restores. It finds mend 2 undone. `fewer_copies_change_nothing_at_full_size` is the same in 40 worlds (ignored).
- `a_copy_of_a_loose_body_is_no_ground`: mend 1. `a_sensor_moved_away_from_an_edge_tells_that_it_left`: mend 3. `a_struck_ball_is_told_of_by_a_sensor_across_a_seam`: the farther look, and mend 4.
- `what_is_put_far_past_an_edge_is_seen_there` and `a_sensor_beside_what_leaves_from_far_inside_tells_nothing`: what is put far past an edge, and what a tick moves from far inside.
- `what_is_put_asleep_on_an_edge_stays_asleep`, and `what_leant_on_a_box_put_aside_over_an_edge_falls`: only a sleeper's copy leaves a sleeper alone.
- `what_goes_back_from_what_went_over_an_edge_sleeps_as_soon`: a copy that goes.
- `a_loose_sensor_tells_across_a_seam`.

**Reviewed.** `reviews/phys82d-ruling.md` (Decision Maker, 2026-12-28): approved with six changes, all made, and an addendum on three faults found late.

**Done when.** As PHYS-82a.

### PHYS-82b A `Bodies` type before the backend's set

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-82d | blocked: closed as not worth building (`reviews/phys82d-ruling.md`) |

**Closed** by the Decision Maker (2026-12-28). A restore is at most 19% of a restore with its first step, so the 30% that this waited for cannot be reached. A game that shows the need gets a new package.

**Scope.** All that asks for a body asks a type of the engine's own, behind which the backend's set sits. No bit and no golden changes on either step, and no bench is more than 1% slower.

### PHYS-82c Bodies of the engine's own

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-82b | blocked: closed as not worth building (`reviews/phys82d-ruling.md`) |

**Closed** as PHYS-82b is.

**Scope.** Keep poses, velocities, masses and sleep in arrays of the engine's own, and take the backend's body set out of the in-house step. Under 4% of the city's step on one core is the backend's own (`reviews/phys11c-route-ruling.md`, 1), and what a static body costs a tick, 0.03 to 0.05 µs (PHYS-13b).

**Tests.** The three rows above, and a restore with its first step faster by what the count promised. `bench_resim_window` and the city's step are no slower. All suites on both steps, in release and debug, with the backend's bits unchanged.

### PHYS-72 The in-house step on one core

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PHYS-65 | done |

**Scope.** Left by PHYS-65, whose review split it off (`reviews/phys65-phys66-ruling.md`). On one core the in-house step takes nearly twice the backend's time in the city. PHYS-82c (which was part of PHYS-67) would win little of it: solving is 40% of the step, finding contacts 32%, the step's own code 14% and the backend's functions under 4%.
Known to be worth a look: joints (16% of the step), the closest points of two shapes (16%), contacts being solved (15%); shares go out by their number of bodies, and a ragdoll costs several times what as many boxes do, so it goes too late;
and an island with one joint is never cut, so one ragdoll in a heap of thousands puts it on one core.

**Gates** (`reviews/phys11c-route-ruling.md`, 1). The backend's own time on one core stays the goal. To close it, by turns on one machine, medians of three runs, in `bench_city_step` with ragdolls and without and in `bench_heap_step` of 1,000 and 4,000:
- one core: at most 1.5 times the backend;
- two cores: at most 1.2 times;
- four cores: no row slower than PHYS-11c left it by over 5%.

No change of bits without a test of the spread of what sleeps (`what_carries_a_load_on_joints_sleeps`, `ragdoll_pile_settles`). If it misses after joints, closest points and contacts have each been worked on, it goes back to a Decision Maker with a profile and is not stretched.

**The gates are missed, and the package is closed with that** (`reviews/phys72-ruling.md`). By turns on one machine, medians of three runs, ms a step and times the backend. In brackets what PHYS-11c left, from one run on another day:

| | Backend | One core | Two | Four |
|---|---|---|---|---|
| City with ragdolls | 9.57 | 16.17, **1.69** (19.0) | 9.44, 0.99 (11.0) | 6.23 (6.9) |
| City without | 6.81 | 9.89, 1.45 (12.0) | 6.25, 0.92 (7.4) | 4.46 (5.3) |
| Heap of 1,000 | 1.50 | 2.76, **1.84** (3.2) | 1.90, **1.27** (2.1) | 1.40 (1.6) |
| Heap of 4,000 | 14.54 | 19.03, 1.31 (20.4) | 13.84, 0.95 (14.8) | 11.51 (12.3) |

The review measured 1.64, 1.88 and 1.36 for the three in bold. On one day, by turns, the settled city went from 15.9 to 12.7 ms, with the backend at 7.7. The gate for four cores is met.

**As built.**
- *A tree of joints* is gone over once each way in a pass (`src/solve/ties.rs`). What a joint makes of its bodies is inverted once a substep, with what a push farther in does folded into it, and speeds change by body and not by push.
- *Joints are worked out again once a body of their island has turned by 0.002 rad* (`ASKEW`). Until then what is off goes on with the speeds. Not where joints make loops, and not where one lets its bodies move apart, as a rope or a slider does.
- *Contacts of what is fixed and at rest*, which most are, leave out the half of the work that is for it. The bits are the same.
- *A sweep ends at once* before a plane that is not reached, and the finder leaves a triangle whose plane is farther than was asked. Whether neighbours block a side of a box in a compound is worked out once.
- *A pair that is slow* is not asked how far ahead to look, and one whose contacts are kept hands its impulses on directly.
- *The turning of a body* takes two of Newton's steps for three under 30 rad/s.

**Tried and taken back.**
- Contacts kept until a pair has moved by 1 mm or 0.01 rad, for 0.1 mm and 0.001: 6% faster, and towers lean 44 mm for 22, a box that creeps over an edge tips late, a heap of ragdolls does not sleep, and two heaps do not go back closely. At 0.2 mm it wins 2% and towers lean 31 mm.
- The closest points begun from last tick's way out and ended sooner: 1%, and the kernel's golden bits change.
- An earlier end of the passes of joints: 2 to 3%, near to where loads on joints were seen to tremble.
- Five substeps for six: 8%, and nine tests fail.
- What a pass does not need moved out of a block: nothing. Wider instructions (AVX2): the same bits and time, and AVX-512 slower. Fewer passes: 3 to 5% in the city, and the heap is slower.

**Limits.**
- *A body that goes round slowly on a joint*, under 0.7 rad/s with nothing that slows it, loses up to 8% of its energy in 10 s. The brake takes more from anything with a load.
- *Heaps that fall cost more than the benches say*, which time heaps that lie still. Let fall and left to sleep for 20 s, on one core, one arrangement: 1,000 boxes 314 ms in all for the backend's 110, 4,000 boxes 16.1 s for 5.4, and those sleep after 14.0 s for 7.4. PHYS-76.

**Tests.** `what_moves_along_a_joint_is_seen_in_every_substep` in `tests/limit.rs`: a weight that goes round on a rope keeps 98% of its speed in 5 s, and a slider the turning of its two bodies. The tests of the spread and all other tests stand as they were.

**Reviewed.** `reviews/phys72-ruling.md` (Decision Maker, 2026-12-27): approved with three changes, all made. The first mends ropes and sliders, which lost their speed. The bars are not lowered; PHYS-76 goes on with them.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-73 What a blow drives into the ground comes out soon

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-69 | done |

**Scope.** Left by PHYS-69: of 7,200 boxes on rough tiles with a load of five times their weight let fall on them, 14 were over 3 cm deep for ten ticks or more on the in-house step, and none on the backend's.

**What it was.** Not that more go in. Of 14,400 such boxes 76 went over 3 cm in and 3 over 8 on the in-house step, 794 and 28 on the backend's: a heavy box that strikes one which lies nearly still turns it so fast that a corner goes in within the tick.
But they came out slowly. The spring of a contact is soft and well damped so that stacks lie still, and gives back 4% of an overlap in a tick, so 6 cm took half a second.

**As built.** An overlap with the ground, or anything that is not moved, that is over 2 cm deep is pushed out faster by 10 a second for what is past the 2 cm, and never faster than 3 m/s as before (`DEEP` and `DEEP_RATE` in `src/solve/blocks.rs`). What rests is not so deep, but for under thousands of times its own weight.
- *Not between moving bodies*: with that too, heaps gained 0.11% of their energy in a tick, over the bar of 0.1%.
- *Not from 1 cm on*: no box of 57,600 stayed in then, but a hull passed through a sheet 1 cm thick, pushed out on the far side, and a box in a hundred gained 1.9% of its energy as it was lifted.
- *Not looked farther ahead* for bodies that something is about to strike. It would mend why they go in, and make contacts that are never met.

**Measured.** Release, 14,400 boxes a row, over 3 cm deep for ten ticks or more:

| | Before | Now | Backend |
|---|---|---|---|
| Loaded, tiles | 23 | 2 | 0 |
| Loaded, one field | | 0 | |
| Loaded, tiles of meshes | | 1 | |
| Let fall, tiles | | 0 | |

In 600 other rooms, 7,200 boxes a row (the review's count): loaded, 12 before and 1 now in tiles, 8 and 1 on one field, 9 and 1 in tiles of meshes, 7 and 1 on one mesh; thrown at tiles 2 and 3; let fall 0 and 0.

**Limits.** What a lift crushes against a ceiling to a few centimetres comes out through the lift, and more often than before: at 0.5 m/s 25 boxes, 22 hulls, 42 cylinders and 58 capsules of 60 each, for 1, 10, 18 and 0 before and 21, 36, 25 and 33 on the backend. A game stops such a lift or takes the body away.

**Tests.** `only_the_ground_pushes_out_faster` in `src/solve/tests/rest.rs`: it is out in ten ticks and two that move are parted as softly as before, in one island and in parts. `tests/beside.rs`: the two tests of loaded boxes allow one of 1,800 more in tiles than in one piece, for two before. The golden hash of `the_same_heap_gives_the_same_bits` went from `6061d668` to `f12ba18d`: its heap comes down hard enough to be over 2 cm in.

**Reviewed.** `reviews/phys73-ruling.md` (Decision Maker, 2026-12-26): approved with a test and texts, all made. The golden hash is approved there.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-74 The in-house step as the default

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-11c, PHYS-76 | done |

**Scope.** Split off PHYS-11c by `reviews/phys11c-route-ruling.md`. The switch, and what a Decision Maker reads before it turns.
The evidence may be made now, on PHYS-76's end. PHYS-76's gates were missed on one core. That weighs against the switch and does not settle it: a Decision Maker rules on it, by the four points of `reviews/phys76-ruling.md`, 6. Until then `rapier` is the default.
- *What is still to be shown*, by an ignored `record` in a test file as `handling` has: tables and drawn frames, both steps side by side, from plain poses with no renderer, 12 frames of each, 0.25 s apart, from the side.
  - *The brake of joints.* A door, a chain of five links, a weight on an arm and a ragdoll held by one hand, let swing: the time to half the swing is within 20% of the same equation in small steps, or no farther from it than the backend's. Say what the equation has for the brake, and what it does without. A first look: a weight on an arm of 1 m has half its swing after 14 to 21 s, and on the backend 95% or more after 30.
  - *The friction of limits.* A limp ragdoll over a ledge, held by a hand, by a foot, and on slopes of 10 to 30 degrees: after 5 s no limb is over 0.25 rad from where it lies without that friction. Any that is, is shown.
- *Ceilings*, measured again after PHYS-76: a restore of 2,000 bodies takes at most 0.35 ms apart, 1.2 in contact and 5.0 over the corner of four regions, and one of 64 in contact over the corner 0.2.
- *Handling* is recorded again, with no new miss.
- *The switch.* `physics.backend` is `engine` by default, and the goldens that change are listed with the reason. A game can still choose `rapier`; when that goes is not decided.

**Built** (`reviews/phys74-ruling.md`: yes, with four changes).
- *The brake of joints has a most* (`BRAKED_TURN`, 0.25 rad/s), as a dry bearing has: a swing loses a little each time, and slow trembling is braked in full.
- *What holds two bodies together is looked at in every substep* (`Row::slide`, `Push::at`). PHYS-72 left it until a body had turned by 0.002 rad, and it lagged behind a small swing and drove it: a weight on a metre that swings by 0.05 rad gained 3% a second without the brake, and lost half of what it should with it.
  What the pushes do is still worked out only then, but in every substep for an arm over 50 times longer than what its body is spread over (`FAR_OUT`). The city on one core takes 2.9% more instructions over 200 steps with all of this WP's changes, and 1.9% more over 520, for 3% allowed (33.12 to 34.09 and 75.77 to 77.21 thousand million). Times on this machine move by a tenth between runs.
- *Friction goes by the push that is left* (`LITTLE` in `src/solve/blocks.rs`). A substep's last pass worked friction out before the push, so a knock that was stopped only then rubbed too little (0.22 for 0.30), and what was being pushed out rubbed too much (0.34 for 0.30, and four times too much between two cars). Where it is out by over 0.02 m/s, both are done once more (`a_knock_rubs_by_how_hard_it_is`).
  A knock that bounces still rubs too little: at a restitution of 0.5 the share is 0.20 to 0.21 for 0.30, for the bounce comes after the last friction. That is as it was before.
- *What came back* (the second and the third ruling). These tests have other limits on the in-house step. All but the first fail by where they start: "without" is with the friction above turned off.

| Test | Measured | Without | Limit before | Now |
|---|---|---|---|---|
| `a_racer_who_leans_on_another_is_not_stopped` | 16 starts: 0.28 m at the most | 0.27 m | 0.2 m | 0.3 m, in-house (NETC-60) |
| the same, and the two others who touch: half a second after the last touch | 16 starts: 0.15 m, 0.77 degrees | 0.14 m, 0.76 degrees | 0.05 m, 0.5 degrees | 0.2 m and 1 degree, and the old limits half a second later, in-house |
| `a_chain_thrown_at_a_floor_gains_nothing`, energy left at 5 m/s | 200 starts: over 0.3 in 2, 0.35 at the most | 1, 0.33 | 0.3 | second-worst of 12 under 0.3, worst under 0.5 |
| `boxes_thrown_stay_on_rough_tiles_of_fields` | 72,000 boxes: 9 sink | 13 | as many in tiles as in one piece | one more |
| `a_heap_on_a_corner_goes_back_closely` | 150 starts: 24 over 0.1 mm from tick 100, 5 from tick 300 | 3 from tick 300 | 0.1 mm from tick 100 | 0.1 mm from tick 300, 0.1 m from tick 100 |
| `pieces_fly_over_a_region_edge` | 200 worlds: 28 awake past 300 ticks, 540 at the most, and 74 with a stack of four | none | 300 ticks, 1.3 m high | 600 ticks, 1.8 m, in-house |
| `a_heap_of_every_shape_settles` | 60 starts: 7 with some awake after 18 s, up to 4 | 25, up to 6 | none | 4, that go under 3 cm in 10 s, in-house |
| `a_body_turned_aside_within_a_tick_is_hardly_ever_deeper`, loose at 60 to 90 m/s | 1.7 million body-ticks: 8 | 9 | none in 50,400 | 1, in-house |

  Of 200 chains at 5 m/s the most gained in a tick is 0.024, and links part by over 0.75 m in none of 200 at up to 90 m/s, and at 150 m/s in 5, and in 2 without: chance. A heap over a corner was over 0.1 mm from tick 300 in 1 of 150 before this WP: 1, 3 and 5 are too few to call a trend.
- *The switch*: `PhysicsWorldDesc::default()` and `physics.backend` say the in-house step, and `rapier` turns both parts off. `EUC_PHYSICS_STEP=backend` has the tests' worlds on the backend's.
  `xtask test-physics-step` runs the suites on that step, and `beside` and `unreached` in release on both.
- *One recorded digest changed*, that of `the_same_heap_gives_the_same_bits`, by the friction above. No other did in `euc_physics` or `euc_vehicles`: those that step a world name their step.

**The evidence.** `record` in `tests/joint_record.rs`, release, on the final code, as the instructions above are. A swing is begun at 1 rad. The equation is that of the rods, in steps of 1/7,680 s, without the brake and with it as the solver has it.

| Swing | By | Half after, s | Left at 10 s | At 30 s |
|---|---|---|---|---|
| Gate, 25 kg, on a post that leans 5 degrees | equation, either; in-house | over 58 | 0.93 | 0.82 |
| | backend | over 58 | 0.92 | 0.80 |
| Weight on an arm of 1 m | equation, no brake | over 58 | 1.00 | 0.99 |
| | equation, brake; in-house | over 58 | 0.92 | 0.78 |
| | backend | over 58 | 0.93 | 0.83 |
| Chain of five links, 1.5 m | equation, no brake | over 58 | 0.99 | 0.98 |
| | equation, brake; in-house | over 58 | 0.93 | 0.82 |
| | backend | over 58 | 0.95 | 0.89 |
| Ragdoll held by a hand | in-house | 1.4 | 0.36 | 0.16 |
| | in-house without the brake | 2.4 | 0.37 | 0.19 |
| | backend | 2.5 | 0.38 | 0.19 |

- *The brake* without a most was refused: by it the weight had 0.12 left after 30 s, the chain 0.56 and the ragdoll 0.13. In 6 s neither a weight nor a chain is over 0.005 rad from its equation (`what_swings_goes_by_its_equation`). Ticks of 1/240 s change nothing.
- *The friction of limits.* 20 starts, 1 cm apart, the limb that points farthest from where it does without that friction after 5 s:

| Limp ragdoll | In-house, median and most, rad | Over 0.25 | Backend | Without the friction, begun 1 mm aside |
|---|---|---|---|---|
| By a hand, hanging | 0.43, 0.45 | 20 | 0.44, 0.58 | 0.19, 0.83 |
| By a hand, from 1 rad | 0.36, 0.41 | 20 | 0.38, 0.58 | 0.16, 0.60 |
| By a foot | 1.21, 1.21 | 20 | 1.53, 2.51 | 0.14, 1.07 |
| Hips 5 cm behind a ledge | 0.70, 2.59 | 19 | 1.54, 2.85 | 0.70, 2.56 |
| Hips 25 cm behind it | 1.74, 3.00 | 20 | 1.71, 2.99 | 0.65, 1.26 |
| On 10 degrees | 0.18, 0.19 | 0 | 0.21, 0.44 | 0.04, 0.20 |
| On 20 degrees | 0.12, 0.25 | 1 | 0.26, 0.52 | 0.08, 0.25 |
| On 30 degrees | 0.24, 0.67 | 6 | 1.50, 1.82 | 0.09, 0.24 |

  The bound of 0.25 rad is **missed**, and accepted: a limp body has no one place to end in, and the backend's step is as far off or farther.
- *Handling*: 19 measures of the record miss their bars on the in-house step and 20 on the backend's, and the 19 are among the 20. The one more is the truck's skid pad on brush tyres at a grip of 1.1. So there is no new miss.
- *Ceilings*: 0.42 ms apart, 1.36 in contact, 6.2 over the corner and 0.10 for 64, on a machine on which PHYS-11c's own build takes 0.43, 1.25, 5.9 and 0.10. Three of the four are over on this machine, and accepted: as shares of the day on which the ceilings were set they are 0.30, 1.03, 4.6 and 0.09, under all four.
- *One core*: 1.51 times the backend in the city and 1.87 for a heap of 1,000, for 1.5: **missed**, and accepted for a default. `docs/guide/bodies.md` says who should choose `rapier`.

**Done when.** `cargo test -p euc_physics -p euc_vehicles -p euc_netcode -p euc_gameplay_net` on both steps; `cargo run -p xtask -- ci --affected`.

### PHYS-75 Loaded arms and tables come to rest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-11c | done |

**Scope.** Split off PHYS-11c by `reviews/phys11c-route-ruling.md`. An arm that lies on its limits under a load, of one link's mass too, and a table on jointed legs under a heavy one go on moving for ever about half of the time. Of 240 of each after 15 s, and how far those that are awake move in half a second:

| | Asleep | Half of the rest move | The most |
|---|---|---|---|
| Arms, in-house | 114 | 132 mm | 303 mm |
| Arms, backend | 14 | 1,390 | 2,710 |
| Tables, in-house | 119 | 11 | 23 |
| Tables, backend | 26 | 66 | 341 |

It can be seen. Start with why an arm at its limit goes on for ever. It does not hold PHYS-74.
Two of 576 heaps of 30 ragdolls (`a_heap_of_ragdolls_sleeps`, drops 1 and 451) come to rest only after 22.6 and 35.2 s. See whether it is the same fault.
And see these, that PHYS-74's third ruling gave limits of their own on the in-house step:
- a stack of four bricks, 2 m high, that a blast left standing sways at about 0.15 rad/s for up to 9 s before it sleeps (`pieces_fly_over_a_region_edge`: 28 of 200 worlds are awake past 5 s);
- of a heap of every shape, boxes, hulls and dumb-bells are awake after 18 s in 7 of 60 starts, up to 4 in one, and go up to 12 mm in 10 s more (`a_heap_of_every_shape_settles`).

PHYS-77 is another fault: with it mended 113 arms and 133 tables of 240 sleep, about as many as before. Nor is it that joints chase rounding.

**Gates.** Of the same 240 of each at least 216 sleep within 15 s, and none that is awake moves over 1 mm in half a second.

**Built.** Two causes, each mended.
- *A stop threw back what fell on it.* The limits of joints were solved one after another, each as if the rest of its chain hung loose. With a load at the end each pushed for too long, and the last link came off its stop as fast as it had come, for ever. A stop that is pressed is now solved exactly with the locks of all that hangs together (`Row::press`, `src/solve/joint.rs`; `Ties::pass_web`, `src/solve/ties.rs`), also in the pass in which it is met. One that would pull is let go, and the joints are solved again without it. A limit with a spring is solved as before, and so are all limits of an island in which any joints make a loop: a stop in a ring may hold what the rest of the ring holds too, and solved exactly one ring in nine flew off (`limbs_in_trees_and_rings_gain_nothing`). A loaded arm that hangs on a ring, or touches one, may still tremble.
- *A table handed its load on too slowly.* What a table gets from its load comes to its legs a little more with each pass, and four were too few for over five times its own weight. A substep has up to 12 where something touches what hangs together, goes against it by less than 0.5 m/s, and weighs over three times as much (`laden`, `laden_passes`, `src/solve.rs`).

What hangs together is solved by itself (`Web`, `src/solve/ties.rs`): when a stop comes in or goes only its own joints are worked out again, and only a ragdoll that has turned is, not all of its island. Without that a falling pile of 30 ragdolls cost 59% more.
As first built it cut one chain in two where its joints were not made in the order of its bodies, and they came off. The review found that; `joints_hold_in_whatever_order_they_were_made` has it now.

| What | Bound | Before | Now |
|---|---|---|---|
| Arms asleep after 15 s, of 240 | 216 | 113 | 240 |
| Tables | 216 | 133 | 239 |
| The most that one awake moves in half a second | 1 mm | 220 mm (of 60 arms), 14 mm (of 60 tables) | 0.93 mm |
| Tables on a floor that goes at 2 m/s, of 40: under 1 mm in half a second, and the most | | 18, 11 mm | 35, 1.1 mm |
| Eight links flung at their stops at 50 rad/s: how far past the first | | 0.09 rad | 0.005 |
| 192 heaps of ragdolls: half asleep after, over 7 s, over 12 | | 4.8 s, 4, 1 | 4.9 s, 7, 1 |
| City with ragdolls on one core, instructions over 80 steps and 300 | | 13.92 and 48.15 thousand million | 13.71 and 46.38 |
| 30 ragdolls falling on each other, 360 steps | | 12.7 | 12.5 |
| The same with a box of 1,350 kg on them | 20% more | 14.7 | 16.5 |

One drop in 25 over 7 s and one in 100 over 12 was found over 576 drops, so the heaps are as they were. Drops 1 and 451 rest after 4.8 and 4.4 s now, and another one in the 192 is awake after 15: it is chance which.

**Known limit.** With three times these loads, up to 30 times its own weight, half of the tables tremble by 3 mm, and with ten times nearly all by 1 cm. Arms hold three times as much, and with ten times a third are awake.

**Not this.** The stack of four bricks and the heap of every shape have no joints. Nothing here changes a bit of theirs, and their tests keep their limits: PHYS-78.

**Found on the way.** Rings of hinges with limits, spun in space with nothing that slows them, gain energy, up to ten times theirs in 3.5 s. They did before this too: PHYS-79.

**Mended on the way: a restore that did not go on as it had.** Two faults of PHYS-10e, about one time in 40 in `what_is_gone_is_left_out`, as often before this package.
- Contacts were looked for with the velocity that a body driven by its pose had in the last tick, which a restore does not bring back. A lift now has this tick's before they are (`lead`, `src/world/step.rs`).
- A body that lay on something that is gone was woken, but its time to sleep went on from the snapshot's, where the step begins it anew.

Of 477 tries over 159 ticks none differs now, where 12 did, by up to 0.2 m. On regions 9 of 477 do, by less than 0.0001 mm, as PHYS-10e tells of bodies by an edge.

**Tests.** `what_carries_a_load_on_joints_sleeps`: the 240 of each in release and 8 in debug, at least nine in ten asleep and none awake that moves by 1 mm. `a_loaded_table_rests_on_a_floor_that_goes_along`, `joints_hold_in_whatever_order_they_were_made`, and in `tests/joints_random.rs` `limbs_in_trees_and_rings_gain_nothing`. `what_is_gone_is_left_out` (`tests/replay.rs`) goes back at three ticks.

**Reviewed.** `reviews/phys75-ruling.md` (Decision Maker, 2026-12-27): approved with changes, all made. The floor and the flung links are its figures. It leaves the known limit and files nothing more.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-78 Stacks and dumb-bells that rock before they rest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-75 | done |

**Scope.** Left by PHYS-75, where the two are described. No joints are in them. A stack of four bricks, 2 m high, sways at about 0.15 rad/s for up to 9 s, and of a heap of every shape up to four still tremble after 18 s in 7 of 60 starts.
Find where the swaying gets its energy or why so little of it is lost. PHYS-76 tried more passes, more and less sag and more damping on big heaps, and has what each costs.

**Gates.** The limits of the two tests go back to those on the backend's step: 300 ticks and 1.3 m high in `pieces_fly_over_a_region_edge`, over 200 worlds, and none awake in `a_heap_of_every_shape_settles`, over 60 starts. The city and the heaps of PHYS-72 are no slower by over 2%. If each cause found has been worked on once and a gate is missed, it closes with its numbers.

**What was found.** Nothing feeds either of them.
- *The stack rocks as one, from edge to edge, as a real one does.* Of a rigid slab 2 m high and 0.4 m thick each knock leaves 89% of the energy. The step left less even before this, 75 to 80%, of a slab as of four bricks. With the brake it is less again: that is chosen for sleep, not because real ones do. The backend's step takes about as much from the slab, and far more from the bricks, for they sink into each other there.
- *What is awake in the heap mostly lies still.* Of 13 in those 60 starts 9 have no speed at all: they touch a cylinder or a capsule that rolls to and fro in a hollow, at 1 to 2 rad/s and for ever, for nothing slowed what rolls. The others are dumb-bells on their round ends. The backend's step is no measure: there 32 of the 60 have some awake, up to eight.

**Built.** Two brakes on how bodies tilt against each other (`Block::brake`, `src/solve/blocks.rs`), once a substep, by how hard they press.
- *What rolls* (`roll_brake`) is held back by a hundredth of its weight at its radius: a ball loses 0.07 m/s in a second. One at 5 m/s goes 109 m with the default `angular_damping`, and 178 m undamped. It is a plausible middle value, and `physics.rolling_resistance` sets it for a world, from 0 to 0.1. For a value per material see PHYS-81. Two that are round roll on each other as one of the radius that both make.
- *What rocks* (`rock_brake`) is held back by three tenths of what its weight turns it back by, while its centre rises. Only where it stands on at most two points and on something level enough (45°), and turns by over 0.05 rad/s; from 1 rad/s on by less, for that tumbles.

Each limit is there for a fault that was seen without it: a brake on all contacts kept 78 of 200 small stacks trembling, one on what falls too held boxes up that were about to tip over, and one on contacts from the side took the turn out of cars that push each other.

| What | Before | Now |
|---|---|---|
| 200 worlds of bricks thrown on a floor: awake past 5 s, and the last | 50, 7.1 s | 0, 4.9 s |
| 30 stacks of four pushed over at 0.18 and 0.3 rad/s: the last sleeps after | 3.0, 6.6 s | 2.0, 3.6 s |
| 60 heaps of every shape, some but round ones awake after 18 s | 7 | 0 |
| 1,600 heaps of 40 boxes, some awake after 17 s | 3 | 3 |
| Falling and settled heap of 1,000, instructions over 240 steps | 8.57 thousand million | 8.38 |
| City with ragdolls, one core, four rounds by turns | 21.9 ms | 20.9 |
| City without | 13.7 | 12.8 |
| Heap of 4,000, instructions over 150 steps | 27.99 thousand million | 27.59 |

The city and the heap of 4,000 are the review's. In 400 other worlds of bricks it found 2 awake past 5 s, the last at 5.5 s, for 82 without the brakes.

**What it costs.** Things are harder to knock over: a slab of 2 by 0.4 m, a cabinet and a monolith take 12 to 13% more speed, a crate of 1 m and a domino of 5 cm 6 to 7%, and
that domino 27% more steady push (review). Crates over an edge, leaning planks and dominoes in a row fall as before.

**Gate that is not met.** 1.3 m high in `pieces_fly_over_a_region_edge`. In 100 of the 200 worlds a stack of four stays standing, as it did, and sleeps. It falls over on the backend's step. That is no fault, and the test keeps 1.8 m.

**What changes for a game.** Balls, cylinders and capsules come to rest by themselves on level ground, and stay on a slope of up to about half a degree. One at rest stays asleep on 1° too, and one that rolls already goes on at 0.6°. Vehicles do not change by a bit in the pursuit tests: wheels are no bodies. All bits of worlds in which something rolls or rocks change.

**Tests.** New: `a_tall_stack_stops_swaying` (`tests/step.rs`) and `pieces_that_land_on_each_other_sleep` (`tests/destruction_bulk.rs`). `a_heap_of_every_shape_settles` has 30 starts and none awake. Changed:
- Tests of rolling reckon with the brake; the solver's own have it off.
- `what_carries_a_load_on_joints_sleeps`: 2 mm for 1. Of 2,400 tables 23 were awake before and went up to 1.4 mm in half a second, and now 15 and up to 1.8. The 240 of the test had 0.93 by luck.
- `round_bodies_roll`: on tiles 5 mm for 1, and a cylinder on a mesh 5 mm for 4 and 0.5 m/s across. Over 400 speeds each they hop and veer as they did before; the four in the test had been lucky.
- `events_across_a_seam_are_those_of_one_region` rolls at 8.6 m/s for 9: at 4 speeds of 100 two bodies sleep a tick apart, before 3.
- The solver's golden bits in `the_same_heap_gives_the_same_bits`.

**Reviewed.** `reviews/phys78-ruling.md` (Decision Maker, 2026-12-28): approved with changes, all made. The gate of 1.3 m is missed and accepted.

**Done when.** Both steps for the first of these; `cargo test -p euc_physics -p euc_vehicles`; `cargo test -p euc_netcode -p euc_gameplay_net`; `cargo run -p xtask -- ci --affected`.

### PHYS-80 PHYS-31's band leaves a thin closed mesh by its underside

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-50 | done |

**Scope.** Filed by `reviews/phys50-ruling.md`. A character whose core is in the top of a closed mesh slab 8 to 40 cm thick is pushed down through it, in 2,978 of 3,000 places. The core is behind the triangles of the underside too, and the band (`sheet_push` in `local_frame/band.rs`) takes those for the deepest crossing, though the core has not gone through them. Leave out what the core is behind without piercing it, where that faces away from the push, as `seam.rs` does.

**Built.** `sheet_push` takes only the fronts of what is pierced (or, for a height field, what the core is under), and passes over what the core is behind and has not gone through where that faces away from the push. Where a core goes through both sides of a slab, no front clears both, and the nearer one is taken, where the farther was. An open mesh, and a height field with slopes that face apart, can be left another way than before, and by a shorter one as a rule. A head in the underside of a closed ceiling is put back below it, and a foot in the floor of a closed room stays in the room.

Of 3,000 places in the top of a slab, with the foot of the core up to 17 cm deep, how many end in it or under it:

| Scene | Before | Now |
|---|---|---|
| A slab 8 to 40 cm thick alone | 2,978 | 0 |
| A box wall on it | 2,825 | 0 |
| A box wall beside it | 2,788 | 0 |
| A box wall beside one 0.6 to 1.1 m thick | 745 | 0 |

**Known limits.** A core that is deeper than about half its height is left by the side that it is nearer to, which can be the underside: of 3,000 with the foot 60 to 105 cm deep in a closed slab 2,954 end under it, for 3,000 before. So are open meshes that fold over themselves, and thin spikes.

**Tests.** `a_thin_closed_mesh_is_left_by_its_top`, `a_closed_mesh_room_keeps_who_is_in_it`, and every pin and row of PHYS-31, 48 and 50 as it was.

**Reviewed.** `reviews/phys80-ruling.md` (Decision Maker, 2026-12-27): approved with changes, all made. It has 19 scenes counted before and now.

**Gates.** None of the 3,000 goes down through the slab, nor of those with a box wall on it or beside it. Every pin and row of PHYS-31, 48 and 50 holds.

**Done when.** `cargo test -p euc_physics --features test-faults`; `cargo run -p xtask -- ci --affected`.

### PHYS-81 Rolling resistance by material

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-78 | done |

**Scope.** Filed by `reviews/phys78-ruling.md`. `physics.rolling_resistance` is one value for a world. Give `PhysicsMaterial` its own, combined for a pair as friction is, so that a ball slows on
grass and hardly on steel. A material without one has the world's, and worlds without such materials keep their bits.
The rule for a pair was replaced by `reviews/phys81-ruling.md`, as below.

**Built.** `PhysicsMaterial::rolling_resistance` is an `Option<f32>`. Where one of a pair has it that holds, where both have it the greater, and where neither has it the
world's. It goes with the collider, in its user data, so that batches, regions and restores have it without more. A snapshot and the wire are as they were. Each manifold brings the
solver its own value.

*Not as friction is.* A combine mode would mostly say something wrong here. `Multiply` would make a ten-thousandth of two hundredths, and change every world that has it. With `Average`
grass at 0.05 would be 0.03 for a ball whose maker said nothing. `Min`, which ice has for its friction, would let a ball on it take the ice's. What is softer is what gives way and takes the energy, so the
greater of two is the nearest, and what says nothing has no say.

*Checked* by `a_ball_rolls_as_far_as_the_materials_say`: eight pairs of values, with the ground a body or a batch, made first or second. Each is within 2% of the reckoning, and
goes the same way after a restore. It has no regions: there a collider's copy is a clone, with the same user data.

**Reviewed.** `reviews/phys81-ruling.md` (Decision Maker, 2026-12-28): approved with changes, all made. What each triangle of a mesh is made of does not count, as for friction.

**Done when.** A ball stops on one of two materials where the reckoning says so, within 2%; `cargo test -p euc_physics`; `cargo run -p xtask -- ci --affected`.

### PHYS-79 Rings of hinges with limits gain nothing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-75 | done |

**Scope.** Found by PHYS-75. 4 to 10 boxes in a ring, on hinges with limits of 0.05 to 1 rad, are spun in space with nothing that slows them. Of 600, 497 have over 1.5% more energy after 3.5 s than after half a second, and the worst ten times as much. With ball joints with limits none has over 0.7% more, and with limits that are never met none gains at all. The joints part by at most 8 mm. It is only the in-house step that was tried: count the backend too.
In a ring of hinges most limits hold what others hold already. A stop is solved for what its own joint's locks make of it, and the ring is closed after it. Look there first. To solve stops with the locks in a ring flings it off (PHYS-75).

What damping makes of the 600, looked at every half second for 4 s:

| `angular_damping` | Over 1.5% more | The most |
|---|---|---|
| 0 | 486 | 9.5 times |
| 0.05, the default | 419 | 8.6 |
| 0.5 | 168 | 3.9 |
| 1 | 76 | 2.0 |
| 2 | 9 | 1.2 |

So `docs/guide/bodies.md` said to use ball joints instead.

**Gates.** None of the 600 has over 1.5% more (`limbs_in_trees_and_rings_gain_nothing`, for hinges too), and the joints part by no more than now. The bound of 20 times goes from that test. The city is no slower by over 2%. If each cause found has been worked on once and a gate is missed, it closes with its numbers, and the guide keeps its warning.

**Found.** The limits of those rings could not be met. The test turned `frame_a` of each joint by the ring's corner, and a hinge or a slider paid no heed to the turn of its frames, on either step and without a word: only their places were used. So each hinge of a ring of ten began 0.63 rad from where its limits were meant to be, all ten on the same side, and no way of lying mends that. They pulled against each other for as long as the ring lasted. The code from before has no fault once it is told of the right limits: of the same 600 rings with their hinges made as `D6`, which heeds its frames, none gained over 1.5% on it, and none with the frames left straight and the limits moved by the corner's angle. The ball joints beside them heeded their frames, and gained nothing.

**What was built.** A hinge and a slider lie as their frames do, on both steps (`joint_of`, `src/world.rs`): `axis` is in the frame, and 0 is where the two frames lie alike. Nothing changes where the frames are not turned, and no code in this repository joins a hinge or slider with a turned frame but that test. The joints' solve is as it was.

| The 600, all of hinges | Over 1.5% more | The most | Joints part by |
|---|---|---|---|
| In-house, before | 497 | 9.7 times | 8.2 mm |
| In-house, now | 0 | 1.013 | 1.1 mm |
| Backend, before | 26 | 2.3 | 11.5 mm |
| Backend, now | 2 | 1.017 | 11.9 mm |

So the gate is met for rings whose limits can be met, as the 600 were meant to be. One whose limits cannot be met still gains, as before. The guide and `JointKind::Revolute` say so.

**Tried and left out.** Stops solved together, for what all the ring's locks make of them, and never pushed back: none of the 600 gained with limits that cannot be met either. But a stop that is past its end by more (0.13 rad at the most, for 0.03) stays there, some 200 lines and a pass over the tree for each stop are a lot for rings that are built wrong, and with any push back they gain again (16 to 365 of 600). To begin each substep with no push at the stops leaves 81, and has stops give by up to 0.7 rad in rings that are right.

**Tests.** `limbs_in_trees_and_rings_gain_nothing` (`tests/joints_random.rs`) holds hinges to 1.5% too, and the bound of 20 times is gone. `hinges_and_sliders_lie_as_their_frames_do` (`tests/joints.rs`), on both steps.

**Reviewed.** `reviews/phys79-ruling.md` (Decision Maker, 2026-12-27): approved with three changes to texts, all made. The proof on the code from before is its own. Nothing more is filed.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-77 What hangs between two banks lies still under a load

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-74 | done |

**Scope.** Filed by `reviews/phys74-ruling.md`. The middle plank of the bridge of `a_car_crosses_a_plank_bridge_and_stands_on_it` goes up and down as the car stands braked on it, 24 places a row, in 5 s, without the most that the brake of joints has now and with it:

| Banks nearer by | Backend, median and most | As built | At 0.25 |
|---|---|---|---|
| 0 | 3.6, 6.9 mm | **33, 35** | 3.9, 18 |
| 5 mm | 3.8, 9.1 | **11, 19** | **14, 22** |
| 1 cm | 3.8, 7.1 | **8.7, 13** | **13, 17** |
| 2 cm | 3.8, 6.3 | 7.2, 10 | **8.7, 15** |
| 5 cm | 2.5, 6.3 | 2.8, 7.0 | 2.4, 5.6 |
| 10 cm | 2.9, 5.9 | 1.7, 9.1 | 1.7, 5.3 |
| 20 cm | 1.8, 6.4 | 1.4, 12 | 1.4, 34 |
| 30 cm | 6.0, 13 | 2.2, 44 | 1.7, 9.5 |

On the straight deck it went round in three ticks, for ever. It is not the car's: a box of 1,350 kg does the same. More brake does not help. The backend's deck sinks by 1.07 m where the in-house one sinks by 2 cm.
Find why a deck that is pulled straight goes on. Begin with one plank between two banks, and with what a joint that pulls nearly along its bodies makes of a push across them. Then the longer tail at 20 and 30 cm. `BRAKED_TURN` may be moved, inside the bars of `a_swing_goes_on`. Look first whether it is one fault with PHYS-75's, and say so there.
Since that table was made small swings gain no energy any more (PHYS-74), so measure it again first.

**Gates.** In the 192 runs, as a test in release with fewer in debug: at each slack the deck moves by at most 4 mm in the median and 10 at the most, and no car creeps over 10 mm. Arms, tables and heaps sleep as often as before. The city on one core is no slower by over 2%. If each cause found has been worked on once and a gate is missed, it closes with its numbers.

**Built.** Two causes, each mended once.
- *A push each tick was a knock.* A car's wheels give a plank of 60 kg nearly 2 m/s down at once, 60 times a second. A plank that hangs jumped by millimetres before its joints turned it back. What a game has pushed a body on joints by, on average over about the last second, now works through the tick as a force (`Known::steady`, `src/world/step.rs`, and `src/solve/rest.rs`). It is taken out of the body's velocity whole in every tick in which the game pushes, and what is left of the push acts at once. On a body that the ground holds the whole push is a force, as before.
  So a push that lasts is a force after about a second, and one that changes from tick to tick is a knock. That is what a game's own spring needs: given as a force it acts 5/12 of a tick late, gains energy, and at 2 Hz without damping goes from 0.13 to 15 m in ten seconds.
  The review asked for a share of today's push in place of the average itself. There a spring that carries a weight never comes to rest: at 4 Hz it still swings by 39 mm after 30 s, for 41 at first.
- *Joints chased rounding.* The place of a body is rounded by about a micrometre. Each substep pulled that together, and what is off along a deck that is drawn nearly straight moves it a hundred times as far across. So it never lay still, and swung on for minutes. A joint that is off by 0.01 mm or 0.00001 radians is left so, and far from the origin one whose places are off by no more than the numbers round there (`NEAR`, `src/solve/joint.rs`).

`BRAKED_TURN` stays at 0.25: without it, and with softer joints, the deck went on.

| Banks nearer by | The deck before, median and most | Now | The car creeps now, the most |
|---|---|---|---|
| 0 | 0.4, 3.5 mm | 0.09, 0.2 | 2.5 mm |
| 5 mm | 12.6, 20.6 | 0.02, 0.1 | 0.8 |
| 1 cm | 15.9, 42.6 | 0.02, 0.2 | 1.6 |
| 2 cm | 14.6, 30.3 | 0.02, 0.3 | 1.7 |
| 5 cm | 0.8, 10.2 | 0.02, 1.4 | 3.8 |
| 10 cm | 2.9, 9.7 | 0.02, 1.1 | 1.6 |
| 20 cm | 2.4, 24.6 | 0.10, 0.9 | 1.3 |
| 30 cm | 4.6, 57.6 | 0.31, 1.1 | 4.5 |

| What | Bound | Found |
|---|---|---|
| The deck, at each slack | 4 mm in the median, 10 at the most | above |
| The car | 10 mm | above |
| Asleep after 15 s, of 240 arms and 240 tables | as many as before | 113 and 133; 113 and 125 before |
| The city on one core, 80 steps, instructions | 2% | +0.7% |
| Restoring 64 bodies in contact, the median of 8 runs | 5% | 0.117 ms, as before; 2,000 in contact in regions 6.97 ms for 6.37 |

**Not the fault of PHYS-75.** As many loaded arms and tables go on moving as before.

**Known limit.** With no slack at all and a stiff box of 1,350 kg for the car, or one plank that heavy, a deck of twelve still goes up and down by 9 to 25 mm (27 before for the box). There no shape of the deck carries the load: it is held by what the joints are off, and the equations are solved in too few digits to take the bounce out in four passes. With eight it is 5 mm. 5 mm of slack in 12 m is enough.

**Known of pushes that end.** While the game still pushes a body otherwise, a push that ended is let go over about a second. A sled that is drawn on by its velocity, and was pressed down by 1 m/s a tick, hops by 7 mm when that ends and is 97 mm behind. A body whose velocity is set every tick, with a chain hanging on it, sinks a little faster (4.82 m in 10 s for 4.21). A spring without any damping may grow by up to 0.3% a second, at about 0.4 Hz; one with 0.5% never does.

**A restore over a region's edge.** A body that crosses an edge has a new handle in the backend, so what it does after a restore differs in the last bits now and then, and that is **more often than before**. Of 200 heaps of `a_heap_in_a_region_goes_back_bit_for_bit`, with the edge moved on by a millimetre each time:

| | Before | Now | 100 mm nearer the origin, before | Now |
|---|---|---|---|---|
| Differ when gone back to at once | 4 | 28 | 42 | 52 |
| Differ when gone back to a second later | 95 | 147 | 152 | 114 |
| The most | 0.9 µm | 1.9 µm | 1.0 µm | 1.9 µm |
| Over the test's bound of 0.1 mm | 0 | 0 | 0 | 0 |

Likely, but not proven: a joint used to pull such a difference away, and now leaves it when it is inside the margin. The test's own heap goes back bit for bit both ways. PHYS-82a takes that away.

**Tests.** `a_loaded_bridge_lies_still` (`euc_vehicles`, the 192 runs in release and 8 in debug), `a_loaded_deck_comes_to_rest` near the origin and 1 km out, `a_steady_push_on_what_hangs_is_no_knock`. All three fail without the change. For what the first form got wrong: `a_games_spring_gains_nothing_on_a_joint`, `a_games_spring_that_carries_a_load_gains_nothing`, `a_push_that_ends_leaves_little`, and `a_pushed_plank_goes_on_bit_for_bit` for snapshots.

**Reviewed.** `reviews/phys77-ruling.md` (Decision Maker, 2026-12-27): approved with changes, all made. Its addendum approves the average in place of a share.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-76 Round bodies on flat ground, and heaps that come to rest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-72 | done |

**Scope.** Split off PHYS-72 by `reviews/phys72-ruling.md`. The last package for one core; each of 1 to 3 is worked on once.
1. *Faces first.* Of 1,940 pairs that the settled city asks the finder about in a step, 1,129 are balls, capsules and cylinders on the ground, and take 3.3 ms of its 4.0: a quarter of the whole step. A cylinder on the slabs takes 7.6 µs, a ball or a capsule on the height field 3. One whose deepest points lie over the inside of a flat face, of a triangle or a box, is answered in closed form, and the search of the closest points is for the rest. Begin by counting how many do. The kernel's reference tests stand with their tolerances, and goldens that change are listed.
2. *Why a heap of 4,000 sleeps after 14 s for the backend's 7.4*, in parts and whole.
3. *What sleeps costs nothing*: 1,000 bodies asleep take at most 0.02 ms a step, for 0.06 and with workers 0.12.
4. *A new bench*, `bench_heap_rests`: heaps of 1,000 and 4,000 let fall and left for 20 s, with one core, two and four, and the step in which the last sleeps. It is reported and has no bar.

*To know, and not to do here*: shares go out by their number of bodies and not by what they cost, and an island with one joint is never cut. Neither changes one core.

**Gates.** PHYS-72's, unchanged, in the same four scenes. The heap of 4,000 sleeps within 1.25 times the backend's time, as the median of 8 arrangements. Towers and stacks lean no more than now. The review expects the city to pass and the heap of 1,000 to miss.

**The gates are missed, and the package is closed with that** (`reviews/phys76-ruling.md`). By turns on one machine, medians of three runs, ms a step and times the backend. In brackets what PHYS-72 left:

| | Backend | One core | Two | Four |
|---|---|---|---|---|
| City with ragdolls | 10.16 | 15.35, **1.51** (1.69) | 9.05, 0.89 (0.99) | 5.96 |
| City without | 7.34 | 9.09, 1.24 (1.45) | 5.86, 0.80 (0.92) | 4.36 |
| Heap of 1,000 | 1.51 | 2.82, **1.87** (1.84) | 1.95, **1.29** (1.27) | 1.47 |
| Heap of 4,000 | 14.75 | 19.56, 1.33 (1.31) | 14.19, 0.96 (0.95) | 11.66 |

The review measured on a slower machine, one core and two: the city 1.45 (single runs 1.41 to 1.57) and 0.85, without ragdolls 1.21 and 0.85, the heap of 1,000 1.92 and 1.34, that of 4,000 1.32 and 0.97. So the city is at its bar. The heaps are boxes alone, and nothing here is for those.

| What | Bound | Found |
|---|---|---|
| A heap of 4,000 sleeps, in-house and backend | within 1.25 times | 13.9 s and 10.1, 1.38, as the median of 8 arrangements; 13.4 and 10.6, 1.26, of 20: **missed** |
| 1,000 asleep, a step, without workers and with three | 0.02 ms | 0.017 and 0.017 (0.036 and 0.05 before); the backend 0.009. After the review's changes, on a machine a third slower: 0.017 to 0.022 (0.037 and 0.074 before) |
| Towers and stacks | lean no more | the same: the solver is as it was |

**As built.**
- *Counted*: of the balls, capsules and cylinders that the settled city asks about, all but one in 50 lie over the inside of a flat. A cylinder on the slabs took 5.6 of its 7.8 µs in the search for the way out.
- *Over a flat* (`over_flat`, `src/narrow/analytic.rs`): what reaches deepest into a triangle or the nearest side of a box, if it lies over the inside of it, gives the closest points, or the least push while no other way out can be nearer. For capsules, cylinders and hulls. The rustdoc has why it is exact.
- *A capsule beside a triangle* (`triangle_segment`): the nearest of its ends to the triangle and of itself to the three sides.
- *A step in which nothing is live* ends once that is known, and fewer than 64 pairs to look at are met on the calling thread, so a scene asleep wakes no worker.
- *Goldens that changed*: the kernel's bits (`the_bits_are_the_golden_ones`, `the_composite_bits_are_the_golden_ones`). The reference tests pass with their tolerances. The other tests' goldens stand.
- `bench_heap_rests`, one arrangement, 20 s: 1,000 boxes 275 ms on one core for the backend's 116; 4,000 14.2 s, 10.4 on two and 8.7 on four, for 5.2.

**Why big heaps sleep late.** The pit leaves each box a gap, so 28 boxes on each other lean until the gaps are used up. On the backend's step they fall over fast and lie still. In-house the columns creep sideways at 0.1 to 0.2 m/s for ten seconds, held up by contacts that a tick does not settle to the end. Tried, with 6 to 20 arrangements each:

| What | The median sleeps after |
|---|---|
| As it is; whole and not in parts | 13.4 s; 13.9 |
| Three passes; four; six | 13.1; 10.9; 10.4 |
| Four, but not where a part of the heap changed by under 0.01 m/s in the last | 12.7 |
| More sag, 0.15 for 0.03 | 9.2, but a tower leans 690 mm for 5, and over a dozen tests fail; at 0.1 it leans 52 and nearly as many do |
| Less sag, or stiffer | never |
| Damping, the speed of the push, what a knock is | no sooner |

Four passes for islands of over 1,024 bodies would meet the bound at 1.03 to 1.08 times. They cost 16% a step: one core from 1.33 to about 1.54 times the backend, and four cores 13.5 ms where 12.9 is allowed.

**Tests.** The kernel's own, `tests/joints.rs`: `a_heap_of_ragdolls_sleeps` judged 24 drops, none over 12 s, which fails by luck one time in five. Over 576 drops 25 took over 7 s before this package and 21 after, 5 and 6 over 12 s, and half slept within 4.8 s both times. It now judges 48: at most 3 over 12 s and 6 over 7, which fails by luck one time in 250. It finds heaps that all take a second longer, and twice as many slow ones hardly ever. Two of the 576 are awake after 15 s; they rest after 22.6 and 35.2. A unit test in `src/world/step.rs` has a scene asleep end its steps early after a moving body was destroyed.

**Reviewed.** `reviews/phys76-ruling.md` (Decision Maker, 2026-12-27): approved with four changes, all made. The closed forms were checked beside the searches on 3,000,000 random pairs, and the step on 500 random worlds. Both goldens are approved, the bars are not lowered, and four passes are rightly left out.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected`.

### PHYS-84 A static batch brings its contact forms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-06b | review |

**Goal.** Putting a prepared batch into a world makes no contact form and hashes no shape on the tick thread, whether or not the world has seen its shapes.

**Why.** Found by TERR-03 (`reviews/terr03-addendum-ruling.md`): the insert made the contact kernel's form of each new shape on the tick thread, against PHYS-06b's rule that this thread does no work that grows with the batch. `bench_cell_insert` could not see it, since every sample put in a batch that the world had seen in its warm-up.

**Change.**
1. `PreparedStaticBatch` makes the forms of its shapes when it is prepared, and those of its pieces when its cuts are made (`destructible`, `prepare_part_removal` or a first cut). The world takes them over in `insert_static_batch`, and those of the pieces at the first cut.
2. `memory_bytes` counts the forms made in prepare.
3. `hash_words` reads in blocks of 16 KB, and a height field's hash covers its hole bits, 32 to a word, in place of a word for each cell. The hash is never stored or sent.
4. `bench_cell_insert` and `cell_insert_destructible` put a batch in each sample whose shapes and parts the world has not seen.

**Built (review).** As above; the pieces of PHYS-56 (review) are covered too, which this depends on in fact and cannot name in the table, being of a later milestone. The world's registry of shapes now also drops what nothing uses when it takes a batch's forms over; up to 64 unused ones can stay, more in a large world, as before. `attach_collider` makes its form on the spot, as before. A world with in-house detection off pays for forms it does not use, on the worker.

In release on a 4-core container, medians, 5,000 parts into a world of 200 batches with the next `query()`:

| | Before | After |
|---|---|---|
| `bench_cell_insert` (target 0.2 ms, limit 0.5) | 2.80 ms | 0.041 ms |
| Marked destructible | 5.41 ms | 0.124 ms |
| World off the origin, batch prepared for it | 2.81 ms | 0.044 ms |
| World off the origin, batch prepared for `(0, 0, 0)` | 4.41 ms | 1.67 ms |

The last moves the query tree in its parts, as PHYS-51 recorded.

**Tests.** `tests/batch_forms.rs`: `an_insert_makes_no_contact_form`, without a grid, on the corner of four regions and destructible, with a control; `the_first_part_out_makes_one_form`, of what is left of the piece; `forms_from_prepare_change_no_contact`, equal state hashes at each of 240 steps with and without; `a_shape_the_kernel_refuses_is_refused_by_the_insert`, the same error as before and the world left as it was; and `shapes_of_batches_that_left_are_forgotten`, 1,000 batches in and out, with a control. `hash_words_is_the_hash_of_the_bytes` in `src/detect/tests.rs`. No physics golden or determinism hash moved.

**Done when.** `cargo test -p euc_physics -p euc_world_physics`; `bench_cell_insert` in release; `cargo run -p xtask -- ci --affected --test-jobs 4`.

### PHYS-83 Contacts read the triangle's material

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PHYS-02, TERR-03 | review |

**Scope.** Filed by `reviews/terr03-ruling.md`. Friction and restitution of a contact with a mesh or a height field come from the triangle it touches, and `CollisionEvent::Impact` names that material. Before this they were the collider's one material's. Settle first what it costs a step, and that a surface without materials costs nothing more.

**Done when.** `cargo test -p euc_physics -p euc_vehicles`; `cargo run -p xtask -- ci --affected --test-jobs 4`.

**Built.** `src/world/cover.rs` and `Covered` in `src/world/step.rs`; how it works and its limits are in the module's spec. `reviews/phys83-ruling.md` has the ruling, the gates and what they measured. A dynamic body takes no mesh or height field, so no moving body has materials by part. `tests/grip.rs` lays the same ground with a material for each part and all of one, as a mesh, a height field and parts of a static batch, with and without a region's edge through it:

- a box slides, a ball bounces and a ball rolls on each cell as on ground of that material alone, to the bit;
- a box over a border stops between where either side would stop it, and one that lands on an edge bounces by what is under that edge;
- an impact names the material that took most of it, whichever side came first;
- a slide over a border goes on the same from a restore at any tick, and so does a ball that was asleep;
- a body put back by its state alone, after it lay on another part, has the material of where it is again, also where it is a sleeper that is struck in the very next tick.

### PHYS-85 Prepare a height field without its file form

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-84, TERR-03 | review |

**Scope.** Filed by `reviews/terr03-addendum-ruling.md`. `PreparedStaticBatch` gets a constructor for one height field given as checked data. It makes no `.mphys` or `MPSB` bytes, and its handles come from one hash of the field's canonical values, its place, layer, material and tag. The same hash can name the contact form, so the heights are hashed once. `euc_terrain` uses it. A batch read from bytes keeps its handles. Settle first that no part of the engine needs the two paths' handles to be equal.

**Tests.** The same surface, materials, holes and contacts as the batch from bytes, the same refusals, and equal handles on 1 and 4 threads.

**Done when.** `bench_tile_activation` has a median under 0.3 ms in release. If it does not, bring the breakdown: a person then decides about the row. Report the hero tile's time as well. `cargo run -p xtask -- ci --affected --test-jobs 4`.

**Built (review).** `PreparedStaticBatch::prepare_height_field` takes a `HeightFieldBatch`: the field, its place, layer, material and tag. `euc_physics_format::check_height_field` is the check that writing a field makes, now also on its own. A batch from bytes goes through the same code after its shapes are made.

- **Handles.** No part of the engine needs the two paths' handles to be equal. Only `euc_terrain` prepares the ground of a tile, on a server and on a client alike, and no cook writes a tile's collider as a batch. A batch read from bytes has the handles it had.
- **Files too.** The check also refuses, in files too, a flat-scaled field (`scale[1]` of 0) whose steps overflow. It passed before.
- **One hash.** The surface (counts, sizes, steps, holes) is hashed once. That names the contact form, and with the place, layer, material, tag and cell materials it gives the handles. A mask without a hole counts as none, and a negative zero as zero.
- **A contact form of the same surface from bytes** is another entry in the world's registry, since its hash is another. Both are right, and a world has one of the two.

In release on a 4-core container:

| | Before | After |
|---|---|---|
| `bench_tile_activation` (target 0.15 ms, limit 0.3) | 0.58 ms | 0.15 to 0.20 ms over four runs |
| Tick thread with 2 workers: load; activate to unload | 0.027; 0.012 ms | 0.021; 0.010 ms |
| Hero tile, all on the spot | 9.7 ms | 3.1 ms |

**Tests.** `tests/height_field_batch.rs`: `a_field_given_as_values_is_the_ground_of_its_bytes`, 2,000 rays and 30 bodies over 180 steps, equal bit for bit, without a grid, off the origin and on the corner of four regions, with holes and eight materials; `a_bad_field_is_refused_as_its_bytes_are`, 16 cases with the same words; `handles_come_from_the_content_and_nothing_else`, on 1 and 4 threads, with 12 changes that each give another; and `a_field_makes_its_contact_form_once_and_off_the_tick`.

### PHYS-86 Parts that are gone before a batch goes in

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-56, TERR-44 | todo |

**Scope.** Outline, filed by `reviews/terr44-review.md`; expand before starting. A cell of 1,500 trees and rocks with 99
of them felled takes 1.51 ms of the tick to go live, for a row of 1.0: the batch goes in whole, and every piece is built
again without what is gone. Let a prepared batch be told on the job which parts are gone, with the handles of the whole
batch, so that the insert puts the right pieces in. To settle: how a payload kind learns of a cell's recorded removals
while it stages, since they are in the cell's delta until its entities spawn. Second, preparing and `destructible` for
the same cell take 4.0 ms on a worker: see what of it is done twice. Not before a game has such a cell, or the reference
machine is over a row.

### PHYS-87 A sleeping body before a fast kinematic one, on the backend's step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PHYS-11c | todo |

**Scope.** Outline, filed by `reviews/pop28-crate-ruling.md`; expand before starting. With `physics.backend: rapier` a
sleeping dynamic body that a fast kinematic body meets is only woken in the tick of the first overlap, and pushed in the
next. A car on its path at 14 m/s is 0.45 m into a crate of 0.5 m by then and presses it down: 2.9 m/s at most, for
15.2 with the crate awake and 14.0 asleep on the in-house step. One way: before the step, wake what sleeps and meets the
swept box of a moving kinematic body, as `choose_proxies` works them out for `step_subset`. To settle: what it costs a
tick with many movers and thousands asleep; that what lies on a slow lift or beside a door still comes to rest; region
copies and held bodies; that a restore and a subset step wake the same ones; whether a fast dynamic body has the same
fault. When it is done, `a_crate_in_the_road` asks for "thrown" asleep on both steps. Not before a game that chooses
`rapier` needs it.
