# ECS build spec (`euc_ecs`)

| | |
|---|---|
| Module spec | [core/ecs.md](../../modules/core/ecs.md) |
| Crates | `euc_ecs` (L0); `euc_ecs_macros` is specified, not built |
| Level now | v1 partial: storage, schedules, events, snapshots built; systems still take `&mut World` |
| Next level | v1 complete (M1), rollback-grade snapshots and `EntityGuid` (P3b), v2 scheduler (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (1,508 lines) holds `World`, `Entity` (32-bit index and generation, `to_bits`),
  `Component`/`Resource`/`Event` marker traits, `ChildOf`/`Children` with cascading despawn,
  `CommandBuffer` (boxed `FnOnce(&mut World)` ops), events, change ticks (`World::changed`), the seven
  `ScheduleLabel`s, `SystemDesc { name, reads, writes }` and the wave planner (`last_plan`).
- `src/storage.rs` (389 lines): archetype tables with 16 KB chunks and add/remove edges, sparse sets.
- `src/tests.rs`: 17 tests. There is no `tests/` folder and no benchmark.
- **Systems are `FnMut(&mut World)`** (`IntoSystem` in `lib.rs`). Access is declared by hand as string
  names in `SystemDesc`, so the planner trusts the author. Waves are planned but each runs one system
  at a time on the calling thread (`ExecutorMode::Parallel` only records the plan).
- Iteration is `World::entities_with::<T>()` and `entities_with_both::<A, B>()`, which allocate a
  `Vec<Entity>` per call, then `get`/`get_mut` per entity.
- Chunks are not 64-byte aligned (needs an aligned allocator from `euc_memory`).
- No `Relation<R>`, no per-job command buffers, no lock-free id reservation.
- Snapshots: RON and an uncompressed `MSNP` binary (compression comes through `euc_compress` in its own WP).
- Settings: `ecs.settings.ron` has 3 keys, none live.

> **From REPL-08's review.** `EventQueues::send` boxes each event, and readers scan the whole
> queue per type. Replication's change events are opt-in because of it (REPL-23). A note for the
> ECS owner, not a Decided item.

> **From NETC-03.** Netcode keeps an ordered `PredictionSystems` list until system sets and a
> set-restricted run exist. When they land, `PredictionSet` moves onto them behind
> `Prediction::add_system`. A note for the ECS owner, not a Decided item.

## Work packages

### ECS-01 Headless 10,000-tick determinism test

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | done |

**Goal.** A test proves a headless `World` on a kernel `App` runs 10,000 fixed ticks with no window,
GPU or audio, and that two runs from the same seed give the same state hash.

**Read first.** Module spec [Deterministic mode](../../modules/core/ecs.md#what-to-build) (item 16);
`euc_kernel` `App::new`, `AppDesc`, `AppMode::Headless`, `App::step_ticks`; `World::run_fixed_ticks`,
the binary snapshot code in `lib.rs`.

**Change.** Add `engine/crates/core/euc_ecs/tests/headless.rs`. No change to `src/` unless a missing
`pub` blocks the test (then the smallest change, noted in the PR).

**Steps.**
1. Build a world with 1,000 entities carrying `Pos(f32, f32)` and `Vel(f32, f32)`, seeded from
   `euc_math::Rng::stream(seed, StreamId(1))` (check the exact constructor in `euc_math`).
2. Add a `Tick` system that integrates `Pos += Vel * dt` and one that despawns entities that leave a
   box and spawns replacements through the world's command path, so structural changes are covered.
3. Run 10,000 ticks with `run_fixed_ticks`. Hash the binary snapshot with `blake3` (already a
   workspace dependency).
4. Run again from the same seed and compare hashes; run with a different seed and assert they differ.

**Tests.**
- `headless_world_runs_ten_thousand_ticks`: completes, alive count stays at 1,000.
- `same_seed_same_hash`: two runs give identical hashes.
- `different_seed_different_hash`.

**Settings.** None.

**Done when.**
- `cargo test -p euc_ecs --test headless` passes.
- `cargo tree -p euc_ecs -e normal` shows no `wgpu`, `winit`, `cpal` or `gilrs`.
- `cargo run -p xtask -- ci` passes.

**Review.** The test must not read wall-clock time. The spawn path must go through deferred commands,
not direct `spawn` inside iteration.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-a.md` A8; record `reviews/done-sweep/ECS-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ECS-02 Typed query engine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | ECS-01 | done |

**Goal.** Systems and tests iterate components with compile-time typed queries over archetype chunks
instead of `entities_with` plus per-entity lookups.

**Read first.** Module spec [Queries](../../modules/core/ecs.md#queries),
[Change detection](../../modules/core/ecs.md#change-detection) and the `Query` part of the
[Public API sketch](../../modules/core/ecs.md#public-api-sketch); `src/storage.rs`.

**Change.** New `src/query.rs` (and `src/query/filter.rs` if it passes 800 lines); `lib.rs` re-exports.

**API.**

```rust
pub trait QueryData { type Item<'w>; /* fetch from a matched archetype */ }
// Implemented for: Entity, &T, &mut T, Option<&T>, Option<&mut T>, and tuples up to 8.
pub trait QueryFilter {}
pub struct With<T>(PhantomData<T>);
pub struct Without<T>(PhantomData<T>);
pub struct Added<T>(PhantomData<T>);
pub struct Changed<T>(PhantomData<T>);
// Tuples of filters up to 4 mean "and".

impl World {
    pub fn query<D: QueryData>(&mut self) -> QueryState<D, ()>;
    pub fn query_filtered<D: QueryData, F: QueryFilter>(&mut self) -> QueryState<D, F>;
}
pub struct QueryState<D, F> { /* cached matched archetypes, last-seen archetype generation */ }
impl<D: QueryData, F: QueryFilter> QueryState<D, F> {
    pub fn iter<'w>(&'w mut self, world: &'w World) -> impl Iterator<Item = D::Item<'w>>; // read-only D
    pub fn iter_mut<'w>(&'w mut self, world: &'w mut World) -> impl Iterator<Item = D::Item<'w>>;
    pub fn get<'w>(&'w mut self, world: &'w World, e: Entity) -> Option<D::Item<'w>>;
    pub fn for_each_chunk<'w>(&'w mut self, world: &'w mut World, f: impl FnMut(ChunkView<'w, D>));
}
```

**Steps.**
1. Reject at construction, with a panic naming both types, a query that asks for `&mut T` twice or
   `&T` and `&mut T` together.
2. Match archetypes once and re-match only archetypes created since the cached generation.
3. Sparse-set components work in `QueryData` and filters (slower path is fine).
4. `&mut T` marks the column's changed tick on access, not on read-only iteration.
5. Keep `entities_with` and `entities_with_both` working; mark them `#[deprecated]` with a note to use
   `query`. Do not migrate other crates in this WP.

**Tests.** In `src/tests.rs` or a new `tests/query.rs`:
- `query_matches_all_archetypes_with_component` (entities spread over 5 archetypes).
- `query_filters_with_without`, `query_added_and_changed_respect_ticks` (including tick wraparound
  via the existing tick comparison helper).
- `query_optional_component`, `query_sparse_component`.
- `query_cache_picks_up_new_archetype`.
- `conflicting_query_access_panics` (`#[should_panic]`).
- A property test: random spawn/insert/remove sequences, then the query result set equals a naive
  model built from `get` (use a seeded `euc_math::Rng`, 1,000 cases).

**Settings.** None.

**Done when.** `cargo test -p euc_ecs` passes; `cargo clippy -p euc_ecs --all-targets -- -D warnings`
is clean; `cargo run -p xtask -- ci` passes.

**Review.** Every `unsafe` block (allowed in `euc_ecs`) has a `// SAFETY:` comment and a test that
exercises it. No allocation per `iter` call after the first (the cache may allocate on archetype
change only).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A1, with ECS-25 filed; record `reviews/done-sweep/ECS-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ECS-03 Function systems with typed parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | ECS-02 | done |

**Goal.** A system is a plain function whose parameters declare its access, and the planner reads
access from those parameters instead of hand-written `reads`/`writes` strings.

**Read first.** Module spec [Scheduling](../../modules/core/ecs.md#scheduling) and items 10 to 12 of
[What to build](../../modules/core/ecs.md#what-to-build); `World::add_system*` and the wave planner.

**Change.** New `src/system.rs`; `World::add_system*` gain overloads through the new `IntoSystem`.

**API.**

```rust
pub trait SystemParam { /* access: component and resource ids read and written */ }
pub struct Query<'w, D: QueryData, F: QueryFilter = ()>;
pub struct Res<'w, T: Resource>;
pub struct ResMut<'w, T: Resource>;
pub struct Commands<'w>;            // deferred, applied at the schedule's sync point
pub struct EventReader<'w, T: Event>;
pub struct EventWriter<'w, T: Event>;
pub struct Local<'s, T: Default + Send + 'static>;

pub trait IntoSystem<Marker> { fn into_system(self) -> System; }
// Implemented for fn(P0..P8) where every Pi: SystemParam, and kept for FnMut(&mut World)
// (an exclusive system: conflicts with everything).
pub struct System { /* name from std::any::type_name, access set, boxed runner */ }
```

**Steps.**
1. Compute each system's access set from its parameters; the planner uses it. Hand-written
   `SystemDesc.reads/writes` stay accepted for exclusive systems only.
2. A system whose parameters conflict with each other (e.g. `Query<&mut A>` and `Res<A>` on the same
   type) is refused at `add_system` with an error naming the system and the type.
3. `Commands` buffers into the system's own `CommandBuffer`; buffers apply at the sync point in
   system order, then submission order (module spec invariant 4).
4. Add `World::insert_resource`, `resource::<T>()`, `resource_mut::<T>()` if they are missing.

**Tests.**
- `function_system_reads_and_writes` (integration over 3 systems).
- `planner_uses_parameter_access` (two writers of `A` land in different waves; a reader of `A` and a
  writer of `B` share a wave).
- `conflicting_params_refused`.
- `commands_apply_in_system_then_submission_order`.
- `exclusive_system_runs_alone`.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs`; every existing caller of `add_system` in the workspace still
compiles (`cargo build --workspace`); `cargo run -p xtask -- ci`.

**Review.** Access computed from types, not names typed by hand. No new public type from a
third-party crate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A1; record `reviews/done-sweep/ECS-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ECS-04 Run waves in parallel on kernel jobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | ECS-03, KERN-03 | done |

**Goal.** `ExecutorMode::Parallel` runs every system in a wave at the same time on the kernel's job
pool; `ExecutorMode::Deterministic` stays single-threaded and in fixed order.

**Read first.** Module spec [Scheduling](../../modules/core/ecs.md#scheduling) and
[Frame timeline](../../modules/core/ecs.md#frame-timeline); kernel `scope` from KERN-03.

**Change.** `src/system.rs` (or `src/executor.rs`), `World::run_label`.

**Steps.**
1. Give systems disjoint access to the world through an internal unsafe cell type whose soundness
   rests on the planner's conflict check. Document the argument in one `// SAFETY:` block.
2. Run each wave inside `JobSystem::scope`; apply command buffers between waves only where the plan
   marks a sync point.
3. Record per-system time with `euc_diagnostics::profile_scope!`.

**Tests.**
- `parallel_and_deterministic_give_same_snapshot` on the ECS-01 world, at 1, 2 and 8 workers.
- `wave_systems_overlap_in_time` (two systems that each wait on a barrier shared with the other:
  passes only if both run at once; time out after 5 s with a failure, not a hang).
- `panicking_system_reports_name` (the panic reaches the caller with the system's name).

**Settings.** None.

**Done when.** `cargo test -p euc_ecs` passes 20 times in a row
(`for i in $(seq 20); do cargo test -p euc_ecs -q || break; done`); `cargo run -p xtask -- ci`.

**Review.** This is the riskiest WP in the module: Claude reads every `unsafe` line. The planner, not
the executor, decides what may overlap.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A2, with its 20 runs logged (`ci-logs/done-sweep/extra-b10.log`:2 to :23) and ECS-26 filed; record `reviews/done-sweep/ECS-04.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ECS-05 Aligned chunks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | ECS-02, MEM-02 | done |

**Goal.** Archetype chunk columns are 64-byte aligned using `euc_memory`'s aligned allocation.

**Read first.** Module spec [Storage model](../../modules/core/ecs.md#storage-model); `src/storage.rs`;
MEM-02's API.

**Change.** `src/storage.rs`.

**Tests.** `chunk_columns_are_64_byte_aligned` (check the address of the first element of every column
in 3 archetypes); existing storage tests still pass.

**Settings.** None. **Done when.** `cargo test -p euc_ecs`; `cargo run -p xtask -- ci`.

**Review.** Allocation goes through `euc_memory` with the `Ecs` tag, so budgets see it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B7, with ECS-29 filed; record `reviews/done-sweep/ECS-05.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ECS-06 Per-job command buffers and lock-free entity reservation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ECS-04 | done |

**Goal.** Systems running in parallel can reserve entity ids and record structural changes without a
lock, and the result is the same as a single-threaded run.

**Read first.** Module spec [Entity lifecycle](../../modules/core/ecs.md#entity-lifecycle) and item 1 of
[What to build](../../modules/core/ecs.md#what-to-build).

**Change.** `src/lib.rs` entity allocator; `src/system.rs` `Commands`.

**API.**

```rust
impl World { pub fn reserve_entity(&self) -> Entity; } // &self: atomic cursor
impl SpawnCommands<'_, '_> { pub fn spawn(&mut self) -> Entity; } // reserves now, materialises at sync (was Commands until ECS-26)
```

**Tests.** `reserved_ids_unique_across_threads` (8 jobs × 10,000 reservations, no duplicates);
`reserved_entity_materialises_at_sync`; `deterministic_ids_in_deterministic_mode` (same ids across 1
and 8 workers when `ExecutorMode::Deterministic`).

**Settings.** None. **Done when.** `cargo test -p euc_ecs`; `cargo run -p xtask -- ci`.

**Review.** Atomics use the weakest correct ordering with a comment saying why.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-a.md` A3, with ECS-26 amended for Parallel mode's spawn ids; record `reviews/done-sweep/ECS-06.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ECS-07 Reflection bridge for components

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ECS-03, REFL-02 | done |

**Goal.** Components that derive `Reflect` can be registered so snapshots, the agent surface
(`ecs_set`, `ecs_query`) and the editor read and write them by name.

**Read first.** Module spec [Snapshots](../../modules/core/ecs.md#what-to-build) (item 15);
`euc_reflect` after REFL-02; how `euc_engine_mcp` implements `ecs_set` today.

**API.**

```rust
impl World {
    pub fn register_reflect<T: Component + Reflect>(&mut self);
    pub fn get_value(&self, e: Entity, component: &str) -> Option<Value>;
    pub fn set_value(&mut self, e: Entity, component: &str, v: &Value) -> Result<(), EcsError>;
}
```

**Tests.** `reflect_round_trip_through_world`, `set_value_rejects_wrong_shape`,
`snapshot_includes_registered_reflect_components`.

**Settings.** None. **Done when.** `cargo test -p euc_ecs -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No change to snapshot bytes for worlds that register nothing new (existing goldens hold).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A1, with the architect's sign-off (delegated) for the `("euc_ecs", "euc_reflect")` edge in `engine/layers.ron`; record `reviews/done-sweep/ECS-07.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### ECS-08 Benchmarks as verification budgets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ECS-04 | done |

**Goal.** The module spec's hard-limit budgets are measured by `euc_verify` perf gates, replacing the
ignored timing tests.

**Read first.** Module spec [Performance budgets](../../modules/core/ecs.md#performance-budgets);
`euc_verify` `perf.rs` and `budgets.rs`; `cargo run -p xtask -- budgets-sync`.

**Change.** `engine/crates/core/euc_ecs/benches/` (or a `perf` test target registered with
`euc_verify`), the standard fixtures from item 19 (1M simple entities, 100k characters, high churn).

**Tests.** The fixtures build and run in a smoke mode inside `cargo test` (10k entities); full sizes
run under `euc-verify`.

**Done when.** `cargo run -p xtask -- budgets-sync` lists the ECS rows; `cargo run -p xtask -- ci`.

**Review.** No `assert!(elapsed < …)` in unit tests (README rule 11).

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): ECS-08: run the ECS `bench_*` tests on the reference machine and record samples in `verify/baselines/reference/euc_ecs.json` (all `samples` are empty).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-a.md` A3, its benches and `budgets-sync` logged in `ci-logs/done-sweep/extra-b16.log`; the reference-machine run carried to VER-20; ECS-30 filed for the release hard-limit misses; record `reviews/done-sweep/ECS-08.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### ECS-09 `EntityGuid` and its index

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-07 | done |

**Goal.** Entities that are placed or saved carry a stable `EntityGuid(u64)`, and each world maps
guids to live entities, for saves, the world editor and replication.

**Read first.** Module spec item 20 of [What to build](../../modules/core/ecs.md#what-to-build);
replication spec [Data model on the server](../../modules/networking/replication.md#data-model-on-the-server).

**API.**

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct EntityGuid(pub u64); // Component + Reflect
impl World {
    pub fn guid_entity(&self, g: EntityGuid) -> Option<Entity>;
    pub fn assign_guid(&mut self, e: Entity, g: EntityGuid) -> Result<(), EcsError>; // refuses duplicates
}
```

**Tests.** `guid_index_follows_insert_remove_despawn`, `duplicate_guid_refused`,
`guid_survives_snapshot_round_trip`.

**Done when.** `cargo test -p euc_ecs`; `cargo run -p xtask -- ci`.

**Review.** Index maintained by component hooks, not by callers.

**Built.** `EntityGuid` (immutable through `Component::MUTABLE = false`, hand-written `Reflect` as
16 lowercase hex digits, `Display`, `FromStr`), `World::guid_entity`, `World::assign_guid`,
`EcsError::{DuplicateGuid, GuidAlreadySet, ReservedGuid}`, the crate-private hook table that keeps
the index, and the built-in snapshot column, as `reviews/ecs09-design-decision.md` rules.
`tests/guid.rs` holds the decision's tests and `src/guid.rs` its `compile_fail` doctests.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A1; record `reviews/done-sweep/ECS-09.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### ECS-10 Rollback-grade snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-09, ECS-16, ECS-19 | done |

**Goal.** Prediction captures the predicted components of the entities it predicts every tick,
and puts them back on a misprediction, within the module spec's budgets. The copies are typed:
no `Value`, no serde and no new `unsafe`. A restore never changes which entities exist, their
ids, the hierarchy, or anything outside the set.

**Read first.**
- `reviews/ecs10-expansion-review.md` and `reviews/ecs10-expansion.md`.
- Module spec: What to build items 15 and 16, Entity lifecycle, Change detection (removal records)
  and Performance budgets.
- Prediction spec: What to build items 8, 9 and 11, Reconciliation and the Determinism
  requirement.
- Replication spec: What to build item 14 (the client apply path).
- `src/lib.rs`: `insert_inner`, `remove_inner`, `get_mut`, `mark`, `stamp_now`,
  `component_id_of`, `register_component`, `snapshot_column`, `restore_column` and
  `changed_since`.
- `src/storage.rs`: `Archetype::for_each`, `get`, `get_mut`, `set_stamp` and `SparseSet`.
- `src/removals.rs`, `tests/removals_alloc.rs` and `tests/bench.rs` (`bench_rollback_restore`).

**Change.**
- `src/lib.rs`, or a new `src/rollback.rs`, and `src/tests.rs`.
- A new `tests/rollback.rs`.
- A new `tests/rollback_alloc.rs` (`harness = false`, with a `[[test]]` entry in `Cargo.toml`).
- `tests/bench.rs`.
- `verify/baselines/`, in its own commit.
- The docs below.

**API.**

```rust
/// Components a rollback captures and restores, bound to one world. `Copy`, mutable and
/// unhooked only; ordered by `ComponentId`.
pub struct RollbackSet { /* world id, scope, (ComponentId, typed fns) in ComponentId order */ }
pub struct RollbackSetBuilder { /* … */ }
impl RollbackSet {
    pub fn builder() -> RollbackSetBuilder;
    pub fn len(&self) -> usize;
    pub fn contains<T: Component>(&self) -> bool;
}
impl RollbackSetBuilder {
    /// An immutable `T` (`EntityGuid`, `ChildOf`, `Children`) fails to build.
    pub fn with<T: Component + Copy>(self) -> Self;
    /// Capture only live entities holding `M`. Without it, every live entity.
    pub fn scope<M: Component>(self) -> Self;
    /// Resolves each type's `ComponentId`; refuses an unregistered type or two scopes.
    pub fn bind(self, world: &World) -> Result<RollbackSet, EcsError>;
}

/// One capture: the captured entities (with generations, ascending index) and, per set type,
/// the values they held. Owned, `Send + Sync`, cheap to keep in a ring.
#[derive(Default)]
pub struct ColumnSnapshot { /* world id, set fingerprint, entities, typed copies */ }
impl ColumnSnapshot {
    pub fn new() -> Self; // empty, for a preallocated ring
    pub fn entities(&self) -> &[Entity];
    /// The captured value; `None` for an entity not captured, another generation, or no `T`.
    pub fn get<T: Component + Copy>(&self, entity: Entity) -> Option<&T>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColumnRestore {
    /// Captured entities alive now with the captured generation, written.
    pub restored: u32,
    /// Captured entities dead now, or whose slot holds another generation, skipped.
    pub dead: u32,
}

impl World {
    pub fn capture_columns(&self, set: &RollbackSet) -> Result<ColumnSnapshot, EcsError>;
    /// Reuses `snap`'s buffers when it was last filled from `set`.
    pub fn capture_columns_into(&self, set: &RollbackSet, snap: &mut ColumnSnapshot)
        -> Result<(), EcsError>;
    pub fn restore_columns(&mut self, snap: &ColumnSnapshot) -> Result<ColumnRestore, EcsError>;
}
```

**Steps.**
1. **Building a set.**
   - `with::<T>()` asserts `T::MUTABLE` in a `const` block, as `get_mut` does.
   - `bind`:
     - resolves each type with `component_id_of`;
     - refuses a type the world has not registered, naming it (`EcsError::Snapshot`);
     - refuses two `scope` calls;
     - drops duplicates and orders the set by `ComponentId`;
     - records the `WorldId`.
   - Each entry keeps monomorphised capture, restore and get functions over the typed accessors.
2. **Capture.**
   - A set from another world is refused, and nothing changes.
   - The captured entities are the live entities holding the scope marker, or every live entity
     when there is no scope, as of the last flush. Capture takes `&self` and flushes nothing.
     Reserved entities are not alive, so they are not captured.
   - The snapshot keeps each captured `Entity`, with its generation, in ascending index order.
     For each set type it keeps the values the captured entities hold: a `Copy` value is
     copied.
   - `capture_columns_into` reuses `snap`'s buffers when `snap` was last filled from the same
     set, and replaces them otherwise.
   - A scoped capture costs time in proportion to the captured values and the matching
     archetypes, not the world.
3. **Restore checks first.**
   - The checks: the snapshot comes from this world, and it has been filled.
   - A refusal changes nothing, and nothing after the checks can fail.
   - Pending reservations are allowed, because a column restore changes no allocator state and
     flushes nothing.
4. **Restore writes.** The set's types go in `ComponentId` order. Within each type, the captured
   entities that are alive now with the captured generation go in ascending index order:
   - **Captured with `T` and holding `T` now:** the captured value is written in place, with a
     changed stamp at the current change tick. The added tick is kept.
   - **Captured with `T` and not holding it now:** the value is inserted, with both stamps at the
     current change tick.
   - **Captured without `T` and holding it now:** `T` is removed, with a removal record when `T`
     is tracked (ECS-19).
   - **Dead now, or the slot holds another generation:** skipped and counted in
     `ColumnRestore::dead`.
5. **Nothing else changes.**
   - No entity is spawned, despawned or revived.
   - Generations, alive bits, the free list and reservations are untouched, so module rule 3
     holds.
   - These are untouched too:
     - entities outside the capture;
     - components outside the set;
     - `ChildOf` and `Children`;
     - the guid index;
     - resources.
   - The removal log is not cleared.
   - Set types are never hooked, so no hook runs.
6. **Idempotent.** A restore is idempotent, apart from the change stamps of the second write.
7. **Doc comment.**
   - Every written row is a change for `Changed`, `Added` and `changed_since`.
   - Change stamps are not simulation state and are not rolled back. A re-simulated system does
     not base a simulation result on `Changed` or `Added` of a set component.
   - An in-place write moves no row. An insert or a remove moves rows as any insert or remove
     does. Row order, which is iteration order, is not rolled back.
   - A world whose changes are replicated out does not call `restore_columns`.
   - A rollback over N ticks costs one restore and N captures.
8. **Benches.**
   - `bench_rollback_restore` moves to the new API. The fixture stays 2k characters × 4
     components, with every value changed and no structural change.
   - Add `bench_rollback_capture_10k_x8`.
   - Add `bench_rollback_restore_10k_x8`: every value changed, and 1% of entities gain or lose
     one set component.
   - The PR reports a scoped capture of 16 entities × 6 components in a 100k-entity world.
   - `budgets-sync --write` commits the baselines in their own commit.
   - Smoke runs in `fixtures_run_in_smoke_mode`.
9. **What stays.** `snapshot_column` and `restore_column` stay, for RON tools.

**Tests.** In `tests/rollback.rs` unless noted:
- `restore_puts_back_values_on_survivors`. After a capture, the window:
  - edits set values;
  - inserts and removes set components on captured entities;
  - edits components outside the set;
  - spawns and despawns other entities.

  After the restore:
  - the set's columns on the captured live entities equal the capture;
  - components outside the set, and the entities spawned after the capture, are unchanged;
  - generations, alive bits, the free list, `alive_count` and the next eight `spawn` and
    `reserve_entity` ids are unchanged by the restore.
- `restore_after_spawns_and_despawns_matches_capture`:
  - a captured entity despawned in the window stays dead and is counted in `dead`;
  - a slot reused by a new entity is not written;
  - entities spawned after the capture keep every component.
- `restore_is_idempotent`.
- `scope_limits_capture_and_restore`:
  - entities without the marker are neither captured nor written, including one that gains the
    marker after the capture;
  - a captured entity that loses the marker is still restored.
- `restore_refuses_and_changes_nothing`: another world's snapshot, and an unfilled one, each leave
  the world's `snapshot_ron` and its removal records as they were. A capture with another world's
  set is refused.
- `bind_orders_by_component_id`:
  - `with` in any order gives the same set and the same restore effects;
  - an unregistered type is refused, naming it;
  - two scopes are refused.
- `rollback_keeps_guid_index` and `rollback_keeps_hierarchy`. In the window, guids are assigned
  and removed, children are spawned, re-parented and despawned, and the restore runs. Afterwards:
  - the guid index equals a scan of live holders;
  - `Children` equals a rebuild from `ChildOf`;
  - neither changed in the restore;
  - no captured entity was despawned.
- `restore_with_reservations_pending`: the reserved ids come alive as reserved at the next flush.
- `restored_values_are_changes`:
  - `changed_since` and `Changed<T>` report every written row;
  - a re-inserted value is `Added`;
  - an overwritten value keeps its added tick.
- `rollback_removals_are_recorded`:
  - a tracked set component removed by the restore is in `removals_since`, in `ComponentId` then
    ascending index order;
  - a reader from before the restore gets no `RemovalsLost`.
- `snapshot_get_reads_captured_values`: `get` gives `None` for an entity that was not captured,
  for another generation and for an absent type.
- `value_only_window_round_trips_bytes`: when the window held only value edits, `snapshot_binary`
  after the restore equals its bytes at capture, and no row moved.
- `restore_matches_a_model`:
  - seeded `euc_math` RNG, 200 cases of up to 64 random operations: spawns, despawns, inserts and
    removes in and out of the set, edits, re-parentings and scope-marker toggles;
  - the restored world equals a model of the rules above;
  - two worlds from the same seed give identical `snapshot_binary` bytes and removal sequences.
- `rollback_alloc` (`tests/rollback_alloc.rs`, `harness = false`): a steady-state
  `capture_columns_into`, and a restore after a value-only window, allocate nothing (a counting
  allocator, as in `removals_alloc.rs`).
- `compile_fail` doctests: `with::<EntityGuid>()`, `with::<ChildOf>()`, and `with::<T>()` for a
  non-`Copy` `T`.
- Benches: `bench_rollback_restore`, `bench_rollback_capture_10k_x8` and
  `bench_rollback_restore_10k_x8`.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs` and `cargo run -p xtask -- ci` pass, and these docs are
updated:
- **Module spec:**
  - Implementation status.
  - What to build item 15: rollback column snapshots (`RollbackSet`, `ColumnSnapshot`) restore
    values only, and whole-world rollback is ECS-23.
  - Change detection gains one line: a column restore's writes are changes, its removals are
    recorded, and it does not clear the log.
  - Public API sketch: `snapshot(&SnapshotFilter)` and `WorldSnapshot` are replaced by
    `capture_columns`, `capture_columns_into` and `restore_columns`.
  - The prediction Integration row names `RollbackSet` with a scope.
  - The two new budget rows, and the re-measured 2k × 4 row.
- **Prediction spec:** item 8 and the "What is predicted" bullet name a `RollbackSet` scoped to
  predicted entities. Text only.
- **`progress.md`:** the ECS row.

**Review.**
- `restore_columns` never spawns, despawns, revives or touches allocator state.
- Every check runs before any change, and nothing after the checks can fail.
- No entity outside the capture, and no component outside the set, changes.
- Archetype moves and removal records come in `ComponentId` order, then ascending index. No
  `TypeId` order reaches a result.
- A steady-state `capture_columns_into`, and a value-only restore, allocate nothing.
- A scoped capture's cost does not grow with unscoped entities.
- A scoped restore's cost does not grow with entities outside the capture.
- No `Value`, serde, new `unsafe`, settings or crates.

> **Resolution (delegated review, 2026-11-06).** `ChildOf` and `Children` never go in a
> `RollbackSet` (they are immutable). Restoring columns that spawns or despawns entities must leave
> `Children` equal to a rebuild from `ChildOf`, and must give later spawns the ids the captured world
> would have given (ECS-21). Add the tests `rollback_keeps_hierarchy` and
> `rollback_respawns_same_ids`.

**Resolution (delegated review, 2026-10-29).** `EntityGuid` never goes in a `RollbackSet` (it is immutable). Restoring columns that spawns or despawns entities must leave the guid index equal to a scan of live holders, either by running the hooks or by running the hook table's `reset` and rebuilding. Add the test `rollback_keeps_guid_index`.

> **Resolution (delegated review, 2026-11-06, ECS-10 expansion).** A column restore puts the
> set's values back on the captured entities that are still alive with the captured generation.
> It changes nothing else:
> - no spawn, despawn, revive or re-parent;
> - no change to generations, the free list or reservations;
> - nothing outside the capture or the set.
>
> So module rule 3 holds unconditionally, and the two Resolutions above hold trivially. Their
> conditions apply in full to whole-world rollback (ECS-23). A capture is scoped to the entities
> holding a marker, because the client world also holds replicated proxies of the same types.
> See `reviews/ecs10-expansion-review.md`.

**Built (2026-11-06).** `src/rollback.rs` holds `RollbackSet`, `RollbackSetBuilder`,
`ColumnSnapshot` (with `memory_bytes`) and `ColumnRestore`, and `World::capture_columns`,
`capture_columns_into` and `restore_columns`.
- Each set entry keeps its `TypeId`, its bound `ComponentId` and monomorphised capture, restore and
  size functions. A snapshot keeps a `Vec<Option<T>>` per type, one value per captured entity.
- A capture groups the captured positions by archetype, keeping each one's row: a scoped capture
  sorts them, an unscoped one counting-sorts over the archetypes. Each type then finds its column
  once per archetype and reads rows directly, writing every slot once with no clear first. A
  scoped snapshot holds only per-captured-entity bookkeeping, nothing in proportion to the world's
  entities or archetypes.
- A scoped restore, or a sparse type, goes entity by entity in ascending index order through
  `get_mut`, `insert_inner` and `remove_inner`. An unscoped restore of a table type walks the
  type's columns in place (`Archetype::write_each`, which stamps a written row changed and keeps
  its added tick), then makes the inserts and removals in ascending index order, type by type in
  `ComponentId` order. Its index-to-position map lives in the world's scratch
  (`World::rollback_scratch`) with the restore's other buffers, filled and reset entry by entry,
  so a value-only restore allocates nothing after the first.
- On this container, release: `bench_rollback_restore` 0.048 ms, `bench_rollback_capture_10k_x8`
  0.32 ms, `bench_rollback_restore_10k_x8` 0.55 ms. With no budget row: the scoped capture of
  16 × 6 in a 100k-entity world (`bench_rollback_capture_scoped`) 0.0005 ms, and its restore with
  every entity holding the set's types (`bench_rollback_restore_scoped`) 0.0033 ms.
- Tests: `tests/rollback.rs` (the list above, plus
  `rollback_removals_follow_component_id_then_index` and
  `scoped_snapshot_memory_follows_the_capture` and `scoped_snapshot_memory_ignores_world_archetypes`,
  a scoped capture of 16 under 4 KB in a 100k-entity world and in one with over 1,000
  archetypes), `tests/rollback_alloc.rs`, the three `compile_fail` doctests on
  `RollbackSetBuilder::with`, and the rollback fixtures in `fixtures_run_in_smoke_mode`.
- `rollback_respawns_same_ids` is not built: a column restore never touches the allocator, so
  `restore_puts_back_values_on_survivors` checks that the next eight `spawn` and `reserve_entity`
  ids are unchanged instead; the id rule belongs to ECS-23.

**Still open:**
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch29-ruling.md P1. `bench_rollback_restore`, `bench_rollback_capture_10k_x8` and
  `bench_rollback_restore_10k_x8` on the reference machine against their rows. The container
  measured capture at 0.32 to 0.38 ms against the 0.25 ms target.

**Fixed after the done sweep (`reviews/done-sweep/batch11-ruling-a.md` A5.1).** An unscoped
`restore_columns` wrote `pos_of` for every captured entity, so one whose index was past the end
(after a whole-world restore that shrank the world, or a `rebind` to a reserved, unflushed id)
panicked the restore. Only live captured entities are written now, and the others are counted in
`ColumnRestore::dead` as the doc says. Tests:
`a_restore_after_the_world_shrank_counts_the_vanished_entities_dead` and
`a_restore_after_a_rebind_to_a_reserved_id_counts_it_dead`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch29-ruling.md` row 1, with the qa-lead's `verify/baselines/reference/euc_ecs.json` sign-off cited from `reviews/ecs10-pr327-review.md`:14 to :16 and :184 to :188; batch 11's hold (the `pos_of` panic) fixed in #539 (`reviews/b11-fixes-pr539-review.md` E1); carry: the three rollback benches to VER-20 (P1); record `reviews/done-sweep/ECS-10.md`, on the full ci at 1d328cfb (`ci-logs/done-sweep/main-ci-1d328cfb.log`, every step through the budgets check, and `ci-logs/done-sweep/main-ci-1d328cfb-tail.log`, the browser smoke and cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips; main to 96719163 touches none of its crates, per the ruling). Every dependency is `done`.

### ECS-11 Change iteration for replication

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-07 | done |

**Goal.** A caller that knows a component only by its registered name or `ComponentId` can list the
entities whose value of it changed since a change tick, in deterministic order, with no allocation
and at a cost proportional to the entities holding it. Replication's gatherer is the first user.

**Read first.** Replication spec [Integration points](../../modules/networking/replication.md#integration-points), Interface requests
(ecs), "What to build" item 4 and the Server tick pipeline step 1; module spec
[Change detection](../../modules/core/ecs.md#change-detection) and Scheduling's deterministic mode;
`src/lib.rs` (`register_component`, `changed`, `value_changed`, `component_stamp`, `stamp_now`,
`advance_tick`, `register_reflect`, `register_reflected`); `src/storage.rs` (`Slot`, `take_row`,
`push_parts`, `SparseSet`); `src/query.rs` (`Changed` filter); `tests/bench.rs`;
`euc_audio/tests/rt_alloc.rs` (counting-allocator test pattern); review
`reviews/ecs11-expansion-review.md`.

**Change.** `src/lib.rs`, `src/tests.rs`, `tests/bench.rs`, a new `tests/changed_alloc.rs`
(`harness = false`, a `[[test]]` entry in `Cargo.toml`); docs below.

**API.**

```rust
impl World {
    /// The id registered under `name` in this world. Ids are per world (registration order), so a
    /// consumer resolves them per world by name. Bind-time lookup; not for per-tick use.
    pub fn component_id(&self, name: &str) -> Option<ComponentId>;
    /// Live entities whose `component` was inserted or written after change tick `since`, in
    /// storage order (archetypes in creation order, rows in table order; a sparse component's
    /// dense order). Same world history, same order; not stable across a snapshot restore.
    /// Allocates nothing and does not move the change tick. Unknown id: empty.
    pub fn changed_since(&self, component: ComponentId, since: u64) -> impl Iterator<Item = Entity> + '_;
    /// Returns the change tick it was at and moves it on, as a query iteration does. A reader
    /// calls it before `changed_since` and keeps the result as its next `since`.
    pub fn advance_change_tick(&self) -> u64;
}
```

**Steps.**
1. Registration: `register_component` panics, naming the name and both types, when a different
   type asks for a name already registered, or a registered type asks for a different name. The
   same type under the same name returns its id as before. Grep the workspace for clashes and list
   any in the PR.
2. `component_id`: a linear search of the registry by name.
3. One private tick helper used by `changed`, `value_changed` and `changed_since`: with
   `now = change_tick()`, a `since >= now` matches nothing; `now - since >= 2^31` matches every
   holder (the baseline is older than the comparison window; over-reporting is safe); otherwise
   `tick_changed(stamp, since as u32)`, as queries compare. `changed_since` decides the case once
   per call.
4. `changed_since`: for a table component, walk `archetypes` in index order, skip those whose
   signature lacks the type, find the slot once, and stream its `changed` stamps, yielding
   `entities[row]`; for a sparse component, stream the set's `changed` and yield the dense entry
   with its generation. No per-entity location lookup, no collection, no sort.
5. `advance_change_tick`: make the existing `advance_tick` public under this name. Its doc comment
   gives the reader loop: `let now = world.advance_change_tick(); for e in world.changed_since(id,
   last) { … } last = now;`.
6. Doc comment on `changed_since`: a stamp untouched for over 2^31 change ticks can wrap and be
   reported (the clamp pass is not built); removals are not changes (ECS-19).
7. Bench and docs.

**Tests.**
- `changed_since_reports_only_changed`: 100 entities with `Hp`; even indices written through
  `get_mut`, a `&mut Hp` query and `insert` (one third each), ticks read around the writes. The
  iterator yields exactly the even indices; with `since` at the last write's tick it yields none.
- `changed_since_survives_archetype_move`: a write, then two archetype moves; still reported for
  the earlier `since`, not for the later.
- `changed_since_covers_sparse_components`.
- `changed_since_matches_typed_changed`: seeded `euc_math` RNG writes, inserts, removes and
  despawns over table and sparse storage; the iterator's set equals the entities where
  `changed::<T>(e, since)` holds, and two worlds built from the same seed yield identical sequences.
- `changed_since_reports_new_and_reused_entities`: an entity spawned after `since` is reported; a
  despawned one is not; a reused index is reported with the new generation, unequal to the stale
  handle.
- `changed_since_works_past_u32_ticks`: change tick set just below 2^32 (in-crate test); writes on
  both sides of the boundary are reported, and `changed::<T>` agrees.
- `changed_since_stale_since_reports_every_holder`: `since` 2^31 or more behind `now` yields every
  holder; a `since` ahead of `now` yields none.
- `reader_protocol_reports_each_write_once`: alternating writes and reads with
  `advance_change_tick`; every write is reported exactly once, and `changed_since` leaves
  `change_tick()` unchanged.
- `component_id_finds_the_registered_name`: an unknown name gives `None`; an unknown id gives an
  empty iterator.
- `duplicate_component_name_panics`, `component_renamed_panics` (`should_panic` with the message),
  `same_type_same_name_is_idempotent`.
- `changed_alloc` (`tests/changed_alloc.rs`, `harness = false`): after warm-up, iterating
  `changed_since` over table and sparse components allocates and frees nothing.
- `bench_changed_since` (ignored; 100k entities in 8 archetypes, 1% changed) with a 10,000-entity
  smoke run in `cargo test`.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs`; `cargo test -p euc_script -p euc_engine_mcp` unchanged;
`cargo run -p xtask -- ci`. The module spec's Implementation status, Performance budgets (new
`bench_changed_since` row) and Still to do (tick clamp pass not built; `ComponentId` is per world,
unlike the Multiple worlds paragraph), and the ECS row in `progress.md`, are updated. Replication's
spec notes change iteration as met under "ECS hooks", with removals pending ECS-19.

**Review.** Order is storage order as defined above, not index order, and consumers needing a
canonical order sort by their own key. No per-entity location lookup in the walk. One tick helper
serves `changed`, `value_changed` and `changed_since`. No new `unsafe`, no untyped pointer: callers
get `Entity` and read values through typed bindings or `get_value`. Registration panics only on a
real clash.

**Built (2026-11-06).** `World::component_id`, `World::changed_since` and a public
`World::advance_change_tick` (the old `advance_tick`) in `src/lib.rs`. `changed_since` walks
`archetypes` and the sparse set's dense arrays and scans each stamp column in a tight loop
(`StampScan`), so it allocates nothing and does no per-entity location lookup. One private
`ChangeWindow`, decided once per call, serves `changed`, `value_changed` and `changed_since`; the
old `since > u32::MAX` early return is gone. `register_component` panics on a name or type
registered twice with a different partner and names both types. Tests are in `src/tests.rs`,
`tests/changed_alloc.rs` (`harness = false`) and `tests/bench.rs` (`bench_changed_since` with a
10,000-entity smoke run). On the 4-core build container `bench_changed_since` measured a median of
0.07 to 0.085 ms in release, inside the 0.1 ms hard limit and above the 0.05 ms target. On that
2.1 GHz container a bare count scan over 100k `AtomicU32`s takes about 0.02 ms and a resuming
`position` scan about 0.035 ms, so the walk is within about twice its loop's floor; the target is
judged on the reference machine (ruling in `reviews/ecs11-pr319-review.md`), and skipping
unchanged blocks is ECS-20. The removal-records WP from the ruling is numbered ECS-19, since ECS-16 to
ECS-18 were already taken. The registration rule caught one real clash: `euc_replication` bound each
replicated type under its bare `TypeInfo::name`, so two modules' `Health` collided. A typed
`World::component_id_of::<T>()` was added, and replication's `bind` now keeps a registration the
world already has and otherwise registers under `Replicated::NAME`.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): record bench_changed_since on the reference runner and approve its baseline.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A2, with its reference-runner bench carried to VER-20 and the qa-lead's sign-off (delegated) for the `bench_changed_since` baseline row; record `reviews/done-sweep/ECS-11.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### The v2 scheduler, split (was ECS-12)

ECS-12 (P4, XL, depends on ECS-04 and ECS-06) was split on 2026-12-10 into five packages, in
order: ECS-12a (the schedule graph: system sets, ordering through sets, and the ambiguity report
agents read), ECS-12b (a run restricted to one set, which netcode's `PredictionSet` waits for),
ECS-12c (a finished system gives its claim back to the run's pool, so a later conflicting system
can take it in the same run), ECS-12d (the ready-queue executor) and ECS-12e (ambiguities and
order cycles are errors in Deterministic mode). ECS-13 now depends on ECS-12a, the access and
ordering model relations extend; it needs no executor work.

What the split found in the code (`euc_ecs/src/lib.rs` at the time of the split):

- **Ordering.** `World::ordered` is Kahn's algorithm over the anchors (`before`, `after`, one each,
  two for `add_system_between`), ties broken by insertion index, with an `O(n²)` ready list.
  An anchor that names no system is ignored, and a cycle's systems are appended in insertion
  order. Neither is reported.
- **Conflicts.** Two systems that conflict and have no order between them are ordered by
  insertion, silently. That is deterministic for a given registration order, but plugin order
  decides it, which is what the module spec calls an ambiguity. Nothing reports one; `conflicts()`
  lists every conflicting pair, ordered or not.
- **Execution.** `pack` (ECS-32) builds waves; `run_wave` runs a wave of function systems at once
  from one `Pool` split off the world (no `unsafe`), and the next wave starts only when the whole
  wave has finished. A system's claim is consumed by its parameters, so a later system that
  conflicts with it can only run in a later wave, from a later pool.
- **What runs in parallel today.** Of the engine's systems outside `euc_ecs`, 88 registration
  calls use `add_system*` (they take the whole world) and one uses `add_fn_system`, so an engine
  world runs one system at a time whatever the executor. The v2 executor speeds up worlds built
  from function systems; moving engine systems to function systems is each module's own work and
  is not in this split.
- **Deterministic executor.** Parallel mode already leaves the world Deterministic mode leaves,
  at any worker count and finish order (ECS-04, ECS-26, ECS-32 and VER-30's Shuffle runs). The
  outline's "deterministic executor whose output is independent of worker count" is therefore
  the ready-queue executor itself, held to the same tests (ECS-12d); Deterministic mode stays the
  single-threaded reference and is where ambiguities become errors (ECS-12e).
- **Kernel.** The ready queue needs only what the pool has now: jobs that spawn more jobs on their
  own scope, `spawn_inline` (KERN-34) and the four priority lanes. KERN-11's deques, aging and
  parking make it faster but are not a dependency.

Not in this split: command sync points inside a run (today a run has one sync point, at its end;
the module spec's diagram shows more), `par_iter` (What to build item 7), run conditions on
function systems, and the `Schedule` object of the API sketch: the v2 API stays on `World`, as
today's does.

**Ruled by Ollie on 2026-12-10** (PR #985, each on the recommended option):
- **Sets are named labels** (`SystemSet::new("name")`), like system names and anchors, so they
  stay valid when a plugin library unloads; not `#[derive(SystemSet)]` types. The module spec's
  API sketch and the netcode spec's `PredictionSet` are updated to match when ECS-12a lands.
- **Ambiguities are reported everywhere and refused in Deterministic mode only after the engine's
  own are fixed** (ECS-12e), not at once.
- **Deterministic mode stays single-threaded** as the reference; Parallel mode, held to the same
  world at any worker count, is the deterministic parallel executor.

### ECS-12a Schedule graph: system sets, set ordering and the ambiguity report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ECS-04, ECS-06 | done |

**Goal.** Systems can belong to named sets, and sets can be ordered before or after systems and
other sets and nested in each other. The planner builds one graph per schedule in time linear in
systems plus edges, and reports, to code and to agents, every pair of conflicting systems with no
order between them (an ambiguity), every anchor that names nothing and every order cycle. A
schedule with no sets plans exactly the order it plans today.

**Read first.** Module spec [Scheduling](../../modules/core/ecs.md#scheduling), Public API sketch
("Systems and schedules"), Data formats ("Schedule graph export"), [Agent surface](../../modules/core/ecs.md#agent-surface)
(`ecs.schedule_graph`) and the Evolution path's 10-year note (O(systems) to build, machine-readable
conflict explanations). Prediction-lag-compensation spec item 7 (`PredictionSet`). Code:
`euc_ecs/src/lib.rs` `push_system`, `add_system_between`, `ordered`, `order_edges`, `pack`,
`pair_conflict`, `conflicts`, `Plan`, `take_plan`, `system_graph_json`, `system_graph_dot`;
`src/system.rs` `System` (`before`, `after`, `named`) and `query::Access::conflict_with`;
`src/agent_surface.rs` (`ecs_schedule`); `tests/waves.rs`.

**Change.** `src/schedule.rs` (new: sets, the graph, the report); `src/lib.rs` (`ordered` and
`order_edges` move into it; `SystemEntry` keeps a list of anchors and of sets); `src/system.rs`;
`src/agent_surface.rs`; `tests/sets.rs` (new); the module spec's Implementation status and
Scheduling section, and `progress.md`'s ECS row.

**API.**

```rust
/// A named group of systems. Named by text, as systems and anchors are, so a plugin library's
/// sets survive its unload (SCRIPT-15, SCRIPT-23 intern the name).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SystemSet(&'static str);
impl SystemSet {
    pub const fn new(name: &'static str) -> SystemSet;
    pub fn name(self) -> &'static str;
}

/// One end of an ordering edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrderTarget { System(&'static str), Set(SystemSet) }

impl System {
    pub fn in_set(self, set: SystemSet) -> Self;           // any number of sets
    pub fn before_set(self, set: SystemSet) -> Self;
    pub fn after_set(self, set: SystemSet) -> Self;
    // `before` and `after` now add an anchor rather than replace the one anchor.
}

pub struct SetConfig<'w> { /* world, label, set */ }
impl SetConfig<'_> {
    pub fn before(self, target: OrderTarget) -> Self;
    pub fn after(self, target: OrderTarget) -> Self;
    pub fn in_set(self, parent: SystemSet) -> Self;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ambiguity {
    pub schedule: ScheduleLabel,
    pub first: &'static str,          // the one insertion order runs first
    pub second: &'static str,
    pub on: Vec<&'static str>,        // the component, resource or declared names they share
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleReport {
    pub ambiguities: Vec<Ambiguity>,
    pub unresolved: Vec<(&'static str, OrderTarget)>,   // an anchor that names nothing
    pub cycles: Vec<Vec<&'static str>>,
}

impl World {
    pub fn configure_set(&mut self, label: ScheduleLabel, set: SystemSet) -> SetConfig<'_>;
    /// Puts a system already added (of either kind) in a set, by name.
    pub fn add_to_set(&mut self, label: ScheduleLabel, system: &'static str, set: SystemSet);
    /// Declares that the order between two systems does not matter; their pair is not reported.
    pub fn allow_ambiguity(&mut self, a: &'static str, b: &'static str);
    pub fn schedule_report(&self, label: ScheduleLabel) -> ScheduleReport;
}
```

**Steps.**
1. Move ordering into `schedule.rs`. A set is two virtual nodes (its start and its end); a member
   sits between them, `set before X` is an edge from the set's end, a nested set sits between its
   parent's ends. Edges stay `O(members)`, never `O(|A|·|B|)`.
2. Kahn's algorithm over the systems and virtual nodes with a binary heap keyed by insertion index
   (virtual nodes by the insertion index of their set's first configuration), so planning is
   `O((V + E) log V)`, and a graph with no sets gives today's order exactly.
3. Ambiguities: for each pair that `pair_conflict` reports, check reachability in the edge graph
   (one bitset row per system, filled in topological order: `O(V·E/64)`); a conflicting pair with
   no path either way and not allowed is an ambiguity. Index conflicts by what is accessed (one
   list of readers and writers per component, resource or declared name) so the pairs examined
   are the conflicting ones, not all `n²`. Systems that take the whole world (`add_system*`,
   exclusive) are reported by their declared `reads` and `writes`, not as conflicting with
   everything: that is what their author declared, and anything else would report every pair.
4. Cycles: the systems left when Kahn's algorithm stops, grouped by strongly connected component.
   The run keeps today's fallback (they run after the rest, in insertion order); ECS-12e makes
   them an error in Deterministic mode.
5. The plan cache (ECS-33) moves on with `schedule_version`, which every set configuration, set
   membership and `allow_ambiguity` bumps. `pack` and the wave rule (ECS-32) are unchanged; they
   read the new edges.
6. `system_graph_json` gains `sets` (per system, its sets), `ambiguities`, `unresolved` and
   `cycles`, keeping its present keys; `system_graph_dot` draws sets as clusters. The
   `ecs_schedule` tool's output schema and description gain the new keys; bump the tool's version
   if the agent-surface rules require it for added output keys.

**Tests** (`tests/sets.rs` unless named).
- `no_sets_plan_matches_the_old_order`: on the headless fixture's schedule, on a 500-system
  generated schedule with random anchors, and on every engine world the test can build cheaply
  (the `euc_gameplay` sample world), the order equals a copy of the old `ordered` kept in the test.
- `set_before_set_orders_every_member`, `nested_sets_inherit_order`, `a_system_in_two_sets`.
- `ambiguity_is_reported_once_per_pair` (two writers of one resource, unordered; then ordered, and
  then allowed: gone each time); `ordered_through_a_set_is_not_ambiguous`.
- `whole_world_systems_report_by_declared_names`.
- `unresolved_anchor_is_reported`, `cycle_is_reported_and_the_run_still_runs`.
- `plan_cache_moves_on_set_changes` (extend ECS-33's plan-cache test).
- `ecs_schedule_reports_ambiguities` in `agent_surface.rs`'s tests.
- `bench_plan_5000_systems` (ignored, release): planning time and the pairs examined are logged;
  doubling the systems at a fixed density must not quadruple either.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs --all-features`; `cargo test -p euc_engine_mcp` (the
catalogue); `cargo run -p xtask -- ci`. `tests/wave_alloc.rs` still pins 0.

**Review.** Old order unchanged for set-free schedules (the test copies the old code, not a
re-derivation). No per-run cost added: everything here happens at plan time. The ambiguity rule
for whole-world systems is the declared names, and the docs say so.

**Built.**
- **Where.** `src/schedule.rs` (new) holds `SystemSet`, `OrderTarget`, `SetConfig`, `Ambiguity`, `ScheduleReport`, the graph and the report; `World::ordered` and `order_edges` are gone. `SystemEntry` keeps `anchors: Vec<Anchor>` and `sets`; `push_system` takes them as one `(anchors, sets)` argument (clippy's argument limit). `System::before` and `after` now add an anchor.
- **Graph.** One node per system, a start and an end node per set (every set a schedule names gets an entry when it first appears, keyed by the system count then), and a start-to-end edge per set so an empty set still passes order on. Set lookups are by `BTreeMap`. Kahn's algorithm with a `BinaryHeap` keyed `(insertion index, system before set node, node)`.
- **Waves.** `pack` walks the graph's placement order: a set node takes the latest floor of its predecessors, a system the latest of those and of ECS-32's conflict rule. A set-free graph gives the old waves.
- **Report.** Conflicts are indexed by `(space, name)`: a function system's component reads, filter reads and writes and resource reads and writes; a whole-world system's declared `reads` and `writes` in both spaces (so an exclusive function system, which declares none, is never reported). Reachability is one bitset row per node over the reached nodes in reverse order; pairs with a system a cycle left are skipped (the cycle is reported). Cycles are Tarjan's strongly connected components of the nodes Kahn's algorithm left, with more than one node or a self-edge, named in node order (a set's two nodes named once).
- **Reading of the WP.** `add_to_set` is resolved by name at plan time, to the first system with the name, like an anchor; one naming no system is reported in `unresolved` as (that name, the set). A set target names nothing while the set has no member, no nested set and no `configure_set`. `allow_ambiguity` applies in every schedule. The `ecs_schedule` tool stays at version 1: its new output keys are additions, and tool versions are not sent to clients yet (MCP-01). `World::planned_order(label)` is public (a schedule's order without a run); `system_anchors` and `schedule_report_examined` are `#[doc(hidden)]` for the tests and the bench.
- **Ruling applied.** The module spec's API sketch and the netcode spec's `PredictionSet` sketch now use a named `SystemSet` (`PREDICTION_SET`); netcode's code is not moved (ECS-12b).
- **Tests.** `tests/sets.rs`: `no_sets_plan_matches_the_old_order` (the headless fixture's three function systems, four 500-system schedules with random `before`, `after` and `between` anchors, some naming nothing, and a cycle, each against a copy of the old `ordered`), `set_before_set_orders_every_member` (both executors and the waves), `nested_sets_inherit_order`, `a_system_in_two_sets`, `ambiguity_is_reported_once_per_pair`, `ordered_through_a_set_is_not_ambiguous`, `whole_world_systems_report_by_declared_names`, `unresolved_anchor_is_reported`, `cycle_is_reported_and_the_run_still_runs`, and the ignored `bench_plan_5000_systems` (release, best of three: 2,500 systems 14.2 ms and 11,250 pairs, 5,000 systems 24.8 ms and 22,500 pairs, in a container shared with other builds). `euc_gameplay/tests/schedule_order.rs`: the physics, gameplay and animation world, animation installed first and last, every schedule against the same copy. `src/tests.rs` `plan_cache_moves_on_set_changes`; `agent_surface.rs` `ecs_schedule_reports_ambiguities`. `catalogue.json` regenerated.
- **Checks run.** `cargo fmt --all`; `cargo clippy -p euc_ecs --all-targets --all-features -- -D warnings` and `-p euc_gameplay --tests`; `cargo test -p euc_ecs --all-features` (18 targets, all pass, `wave_alloc` still pins 0); `cargo test -p euc_gameplay --test schedule_order`; `cargo test -p euc_engine_mcp --lib` (105) and `--test contract` (6). Not run here: the other `euc_engine_mcp` test targets and `euc_engine_mcp_client`'s `catalogue` test (the container ran out of disk with four builds at once; the catalogue was written by `eucalyptus-mcp catalogue` itself), and `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 1: MARK; built in #1005 (`8b937e526`), #1014 (`218fd0e57`, the bench lock); no PR review: retro read and the ECS human review (public API, scheduler rules) in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### ECS-12b Run one system set

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ECS-12a | done |

**Goal.** A caller runs only the members of one set (with its nested sets) of a schedule, in the
order and with the sync rules a full run gives them, so netcode can move its `PredictionSystems`
list onto a `PredictionSet` (the NETC-03 note at the top of this spec). Moving netcode is not part
of this WP.

**Read first.** ECS-12a; prediction-lag-compensation spec items 7 and 9 and "Integration points"
(ecs); the NETC expansion ruling quoted in its build spec (a set-restricted run "with the same
API"); `execute`, `execute_plan`, the plan cache.

**Change.** `src/lib.rs`, `src/schedule.rs`; `tests/sets.rs`.

**API.**

```rust
impl World {
    /// Runs `set`'s members in `label`, in the order a full run gives them, at the world's
    /// executor mode, with one sync point at the end. Does not advance the change tick for
    /// `Tick` (the caller's re-simulation owns the tick); events flip as after a full run.
    pub fn run_set(&mut self, label: ScheduleLabel, set: SystemSet);
}
```

**Steps.** The plan cache keys on `(label, mode, Option<SystemSet>)`. A restricted plan is the full
order filtered to members, packed with the same rule, so a member never runs before a member it
follows in the full run. Whether events flip after a restricted run is checked against what
re-simulation needs (prediction spec item 9); if it should not, say so in the PR and take the
flag as a parameter rather than guessing.

**Tests.** `run_set_runs_only_members_in_full_order`; `run_set_matches_full_run_on_members`
(snapshot of members' components after a restricted run equals a full run's where non-members
touch nothing); `run_set_allocates_nothing_warm` (in `tests/wave_alloc.rs`); both modes agree.

**Settings.** None. **Done when.** `cargo test -p euc_ecs`; `cargo run -p xtask -- ci`.

**Built.** `World::run_set` as the API says. `Plan` carries `set: Option<SystemSet>` and the cache
(`cached_plan`, `take_plan`, `keep_plan`) keys on it, as `last_run` does, so `last_plan` shows a
restricted run's waves. `plan` filters `graph.order()` to `World::set_members` (`schedule.rs`:
the systems whose direct sets are the set or nest in it through `configure_set(..).in_set`,
walked to a fixed point so a nesting cycle ends) and packs it through `pack_members`, which is
`pack` with a left-out system placed as a set's virtual node: it takes no wave and passes its
predecessors' floor on. No second ordering path. `run_set` looks the set up among the label's
set entries and plans under the world's interned copy of the name; a set the label never named
runs an empty plan (sync and event flip only). Events flip after a restricted run, as the API
says: each re-simulated step is a tick for event readers. If re-simulation should not flip them,
that is a parameter on `run_set` in NETC's move, not a guess here. The change tick is never
advanced. Tests: `run_set_runs_only_members_in_full_order` (exclusive systems; members, a nested
set's member and non-members interleaved; repeated runs; the nested set alone; an unnamed set;
no tick advance; both modes), `run_set_matches_full_run_on_members` (function systems whose
order changes the result, a member that spawns through `Commands`, a non-member untouched; both
modes agree), and `run_set_allocates_nothing_warm` in `tests/wave_alloc.rs` (every pool mode and
both executors).

**Review.** No second ordering code path: the restricted order is the full order filtered.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 5: MARK; built in #1066 (`178b609e0`); no review on record: retro read in the ruling (one ordering path, the full order filtered; a left-out system packs as a set's virtual node); `run_set_runs_only_members_in_full_order`, `run_set_matches_full_run_on_members`, `run_set_allocates_nothing_warm` and `a_cached_plan_equals_a_fresh_replan` pass, and the determinism double run passed; on main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the determinism step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0); main has since moved only by #1062 and #1068, which the ruling's base section covers, and the marking's gate ran the docs readers. Every dependency is `done`.

### ECS-12c A finished system gives its claim back to the run's pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-04, ECS-06 | done |

**Goal.** A function system's parameters borrow from its `Prepared` claim instead of consuming it,
so when its run ends the claim (its columns, sparse sets and resources) goes back to the pool it
came from, and a later system that conflicts with it can claim the same columns from the same
pool. Still no `unsafe`, and a warm run still allocates nothing. Nothing schedules differently yet;
this is what ECS-12d needs.

**Read first.** ECS-35's Built paragraph; `src/system.rs` `Pool`, `Offer`, `ResSlot`, `Prepared`,
`Claimed`, `SystemParam` (`claim`, `fetch`), `FunctionSystem::run_prepared`; `lib.rs`
`run_prepared`, `run_timed`; `tests/wave_alloc.rs`, `tests/param_iter_alloc.rs`.

**Change.** `src/system.rs`, `src/query.rs` (the claim's lifetime on `Query`), `src/lib.rs`.

**API.** `SystemParam::fetch` takes `&'p mut Prepared<'w>` and returns `Self::Item<'p>` (a reborrow)
instead of moving the claim out; `Pool` gains crate-private `give_back(&mut self, Prepared<'w>)`.
`Offer` and `ResSlot` count shared claims, so a shared claim given back lets a writer claim after
the last reader returns. This changes the public `SystemParam` trait again (as ECS-35 did); the
system parameter types and user-written systems do not change.

**Steps.**
1. Make `fetch` reborrow; `run_prepared` returns the `Prepared` (with its claims) instead of closing
   it, and the caller gives it back to the pool, then closes it into the system's spare lists.
2. Shared offers keep a reader count; `claim` refuses a unique claim while readers are out, with
   the existing panic naming both systems (this is the planner's guarantee failing, as today).
3. `run_wave` gives each finished system's claim back (no behaviour change: the wave ends anyway).

**Tests.** `a_given_back_column_is_claimed_again_in_one_pool` (unit test in `system.rs`: claim,
give back, claim mutably again from the same pool); `a_shared_claim_blocks_a_writer_until_returned`;
`wave_alloc.rs` and `param_iter_alloc.rs` still pin 0; every existing `euc_ecs` test passes.

**Settings.** None. **Done when.** `cargo test -p euc_ecs --all-features`;
`cargo run -p xtask -- miri` (the chunk tests); `cargo run -p xtask -- ci`.

**Review.** No `unsafe` and no lifetime transmute; the borrow checker, not a runtime flag, keeps a
given-back claim from being used by the system that gave it back.

**Built.**
- **Why a lock per part.** The WP's API (shared claims as `&'w` borrows moved out of the pool)
  cannot give a column back for a writer once readers have had it, in safe Rust: a `&'w`
  handed to a reader can never be turned back into the `&'w mut` the writer needs. So each
  column, sparse set and resource of a run's pool (`PoolParts`, split off the world as `Pool`
  was) sits behind a `std::sync::RwLock`, and a run holds its parts through lock guards
  (`Lease`) taken on the system's job and dropped when the run ends. The guards are not
  `Send`, so they are taken on the job, never on the scheduling thread.
- **Claims and give-back.** `Pool<'p, 'w>` is the scheduling thread's handle on the parts.
  `SystemParam::claim` records which parts a system takes and how (`Mode`: read, write, or
  the ticks and a sparse index alone) in its `Prepared<'p, 'w>` and holds each in the part's
  count (0, `u32::MAX` for a writer, or the readers), refusing a conflicting claim with the
  existing panics ("writes X while another system holds it", "reads X while another system
  writes it"). `Pool::give_back(&mut Prepared)` (crate-private) releases the counts:
  a written part is free again, a read part is free for a writer after its last reader.
  `run_prepared` returns the `Prepared`; `run_wave` (`run_prepared` in `lib.rs`) gives each
  finished run back and then closes its lists into the system (`RunSystem::close`).
  The counts are what keep claims disjoint, so the locks are never contended
  (`try_read`/`try_write`, a failure is the planner's guarantee failing and panics).
- **Fetch borrows.** `SystemParam::fetch<'s>(state: &'s mut State, fetching: &mut
  Fetching<'s, '_, '_>, info: &RunInfo) -> Item<'s, 's>`: `Fetching` (exported) walks the
  run's claim and leases in parameter order, and every parameter borrows its part for the run
  and no longer, so the borrow checker keeps a given-back claim from being used. `claim` no
  longer takes a `RunInfo` (the `Prepared` carries it). The parameter types and user systems
  are unchanged. A `Query` builds its claim's view (`Claimed`) from the leases into the lists
  it keeps, as before.
- **Allocations.** The lease list's allocation is kept by the system between runs as
  `[usize; N]` words of the guard's size (`LeaseSpace`), since a guard is not `Send`;
  `recycle` checks the layouts agree. `tests/wave_alloc.rs` and `tests/param_iter_alloc.rs`
  still pin 0 in every pool mode. `bench_schedule_500_systems` (release, cloud container):
  median 260 ns a system.
- **Tests.** `system::tests::a_given_back_column_is_claimed_again_in_one_pool` (two writers
  of one column and one resource, one after the other, from one pool) and
  `a_shared_claim_blocks_a_writer_until_returned` (two readers hold; a writer is refused, still
  refused after one gives back, and claims and runs after the last); both fail with
  `give_back`'s release made a no-op (logged in the PR). Every `euc_ecs` test passes with
  `--all-features`. Miri is not published for toolchain 1.99.0, so the chunk tests' Miri run
  was not made.
- **Differences from the WP.** The lock per part (above) is a runtime mechanism the WP's Review
  line did not expect; it is uncontended and only serves the borrow, while the borrow checker
  still ends each parameter with its run. `fetch` takes a `Fetching` cursor rather than
  `&mut Prepared`, so a tuple's parameters can borrow disjoint parts of one run.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 2: MARK; built in #1006 (`b496d855f`), #1012 (`9a929a63e`), #1017 (`9a9be7f3f`); no PR review: retro read in the ruling, the lock-per-part departure accepted and the ECS human review given; Miri's chunk tests in the `b9124849d` run; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### ECS-12d The ready-queue executor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ECS-12a, ECS-12c | done |

**Goal.** In `ExecutorMode::Parallel` a function system starts as soon as every system it must
follow has finished (its ordering predecessors and the earlier systems it conflicts with, the
ECS-32 rule as edges), not when the whole wave before it has finished. Systems run at their own
`TaskPriority`. The world it leaves is the world Deterministic mode leaves, at any worker count
and any finish order, and a warm run allocates nothing.

**Read first.** Module spec Scheduling (the ready queue, priorities, sync order, panics); ECS-04,
ECS-26, ECS-32, ECS-33, ECS-35 above; kernel `Scope::spawn_inline` (KERN-34) and the rule that a
job may spawn more jobs on its own scope; `lib.rs` `execute_plan`, `run_wave`, `run_prepared`,
`WaveSlot`, `RunLists`, `keep_pending`; `tests/waves.rs`, `spawn_order.rs`, `wave_alloc.rs`,
`parallel.rs`, `headless.rs`; `euc_verify/tests/determinism.rs` (T5).

**Change.** `src/executor.rs` (new), `src/lib.rs` (`execute_plan` calls it), `src/system.rs`
(`System::priority`); the tests below; the module spec's Scheduling and Implementation status and
`progress.md`'s ECS row.

**API.**

```rust
impl System { pub fn priority(self, priority: euc_kernel::TaskPriority) -> Self; } // default Normal
```

**Steps.**
1. **Segments.** The plan cuts its order at every system that takes the whole world (they already
   follow every earlier system, ECS-32 B1); run conditions sit only on those systems today
   (`add_system_when`), so they are read with the whole world, as now. A segment is a run of function systems; whole-world
   systems run alone between segments, on the calling thread, as now.
2. **Edges.** At plan time each segment gets, per system, a predecessor count and a successor list
   (one flat array plus offsets, kept in the `Plan`): an ordering edge, or an earlier system in the
   order that conflicts with it. Keep the transitive reduction optional; correctness needs only
   that every such pair is ordered.
3. **Ticks.** Each system's change tick is fixed before the segment starts, in schedule order, as
   `run_wave` assigns them today, so finish order never changes a stamp.
4. **Run.** One `Pool` per segment, one shared state behind a `std::sync::Mutex` (no `unsafe`): the
   counters, the pool, and each system's slot (body and prepared run). Systems with no
   predecessors are claimed and spawned in schedule order. A job takes its slot out under the lock,
   runs unlocked, then under the lock gives its claim back (ECS-12c), puts its slot back, decrements
   its successors and claims and spawns those that reach zero, in schedule order, on the same
   scope. The capture is a scope reference, a state reference and an index, so `spawn_inline`
   holds it. With no job system the same loop runs on the calling thread in schedule order.
5. **Sync and panics.** Unchanged rules: the sync point applies in schedule order (`ran` sorted as
   now); a panicking system's buffer is dropped and the ones that finished keep theirs (ECS-26);
   systems that never became ready do not run, and their bodies are back in place before the panic
   leaves. Every body is restored from the state, whatever panicked.
6. **Lists.** The counters, slots and successor cursors live in `RunLists`, reused, so the warm run
   stays at 0 allocations; the mutex is built in place.
7. `last_plan` keeps reporting waves (the ECS-32 packing), which stay the diagnostic view; the
   executor no longer runs by them. The module spec's Scheduling section says so.

**Tests.**
- `a_ready_system_starts_before_its_wave_mates_finish` (`tests/ready.rs`): A and B have no order;
  C follows only A. A barrier shared by B and C passes only if C starts while B still runs; fails
  with a message after 5 s, never hangs. Fails on the wave executor.
- `ready_queue_matches_deterministic` on the headless fixture and a generated 200-system schedule
  with random access and anchors, at 1, 2 and 8 workers and on `EcsJobs::Shuffle` seeds 1 to 8:
  same snapshot hash and change ticks as Deterministic mode.
- `waves.rs`, `spawn_order.rs` (T1 to T7) and `euc_verify`'s T5 pass unchanged; ECS-26's panic tests
  (T6) pass, with any count that legitimately changes explained in the PR.
- `wave_alloc.rs`: a warm ready-queue run allocates 0 with `boxed_spawns` 0, on every pool mode and
  with no pool.
- `priorities_reach_the_kernel` (a `Critical` system's job carries `TaskPriority::Critical`,
  through the kernel's job tags test hook).
- `bench_schedule_500_systems` before and after, in release; the module spec's rows (1.5 µs per
  system, 0.5 ms for 500 empty systems) still hold.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs --all-features` 20 times in a row (as ECS-04); `cargo test -p
euc_verify --test determinism`; `cargo run -p xtask -- ci`.

**Review.** The riskiest WP in the split: the reviewer reads the whole executor. The planner's
edges, not timing, decide what may overlap; a test that fails on the wave executor proves the
ready queue is real; no `unsafe`, no allocation, no lock held while a system runs.

**Built (review).** `src/executor.rs` holds the plan side (`ReadyPlan::build`: steps and
segments, each segment's per-system predecessor count and successor list, flat with offsets)
and the run side (`run_segment`). Edges: a system's ordering predecessors in its segment, found
through set nodes and systems a `run_set` leaves out, then the earlier systems it conflicts with,
latest first; an edge already implied through the ones added is skipped (ancestor bitsets at
plan time), so a segment where every system writes one resource is a chain, not n²/2 edges.
A segment of one system runs alone through `invoke`, as a wave of one did. `run_wave`,
`run_prepared` and `run_timed` are gone; `WaveSlot` holds the body as an `Option` (out only
while its job runs) and the system's priority, and `RunLists` gains the counts and the ready
queue. The queue is spawned with no lock held, by one thread at a time (a `draining` flag): a
pool that runs a job inline on the spawning thread (no workers, `single_thread`) would otherwise
re-enter the lock, or recurse once per system. After a panic no further system starts; the ones
running finish and keep their commands, a claimed system that never started gives its claim
back, and every body is back before the panic leaves. Run conditions sit only on whole-world
systems, which run alone, so they are read with the whole world as before.

Tests: `tests/ready.rs` with `a_ready_system_starts_before_its_wave_mates_finish` (fails on the
wave executor after 5 s with its message: checked by running it against the old `src/`),
`ready_queue_matches_deterministic` (three generated 200-system schedules over six components
and four resources, with order-sensitive mixing, anchors and entity reservations; 6 ticks;
world values, each component's last change tick and the world tick equal Deterministic mode's
at 1, 2 and 8 workers and shuffle seeds 1 to 8) and `priorities_reach_the_kernel`. The headless
fixture's Deterministic-against-Parallel comparison is `tests/headless.rs`' `determinism`
(ignored; the gate runs it), which now runs on the ready queue. `waves.rs`, `spawn_order.rs`,
`parallel.rs`, the ECS-26 panic tests and `wave_alloc.rs` (0 allocations, `boxed_spawns` 0, every
pool mode and none) pass unchanged. `bench_schedule_500_systems` (release, whole-world empty
systems): 302 to 304 ns a system after, 303 to 307 before, 0.15 ms for 500.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 21: MARK WITH FILING (ECS-39); built in #1082 (`2b25b29c7`). Retro read in the ruling, with the whole executor read (`src/executor.rs`). `a_ready_system_starts_before_its_wave_mates_finish`, `ready_queue_matches_deterministic`, `priorities_reach_the_kernel`, `wave_alloc.rs`, the ECS-26 panic tests and the determinism step's headless comparison pass. One gap on the panic path is filed as ECS-39: a system handed to the kernel before a panic, and not started yet, still runs. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### ECS-12e Ambiguities and cycles are errors in Deterministic mode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-12a | done |

**Goal.** As the module spec's Scheduling section and the `ecs.deterministic` setting say, a world
in `ExecutorMode::Deterministic` refuses to run a schedule with an unallowed ambiguity or an order
cycle, naming every pair or cycle. The engine's own schedules have none, so its tests and replays
keep running.

**Read first.** ECS-12a's report; module spec Scheduling ("Deterministic mode forces ambiguities to
be errors"); `ecs.settings.ron` (`ecs.deterministic`); the engine worlds that run Deterministic mode
(`grep -rn "ExecutorMode::Deterministic" engine/crates`).

**Change.** `src/lib.rs` (`execute` checks the plan's report once per plan, not per run);
`EcsError::Ambiguous` and `EcsError::OrderCycle`; `World::check_schedule`; anchors and
`allow_ambiguity` calls in the engine crates whose systems ECS-12a reports, each with a one-line
comment saying why that order; the module spec's Implementation status and `progress.md`.

**API.**

```rust
impl World { pub fn check_schedule(&self, label: ScheduleLabel) -> Result<(), EcsError>; }
// A Deterministic run of a schedule that fails check_schedule panics with the error's text.
```

**Steps.** First, list every ambiguity ECS-12a reports across the engine's own worlds and tests (the
PR carries the list). Resolve each by an explicit order where the order matters and
`allow_ambiguity` where it does not. Then turn on the refusal. A game whose world breaks gets the
names in the panic and the same report from `ecs_schedule`.

**Tests.** `deterministic_refuses_an_ambiguity`, `deterministic_refuses_a_cycle`,
`parallel_still_runs_an_ambiguity` (reported, not refused); `engine_worlds_have_no_ambiguity`
(builds each engine world a test can build and asserts an empty report).

**Settings.** None; `ecs.deterministic` stays without `live: true` (no world reads it yet).

**Done when.** `cargo test --workspace` (every engine world still runs); `cargo run -p xtask -- ci`.

**Review.** Each resolved ambiguity's order was the insertion order it replaces, so no determinism
golden moves; a moved golden is a finding.

**Built (review).** As above, with these choices and findings:
- **The check.** `World::plan` checks the graph when it plans for a Deterministic run, so once a
  plan; the cached plan carries the answer until the schedule changes. A cycle is reported before
  ambiguities (its systems are out of the ambiguity check). `EcsError::Ambiguous { schedule,
  pairs: Vec<Ambiguity> }` and `EcsError::OrderCycle { schedule, cycles }`; the panic is the
  error's text. `World::check_schedule(label)` as in the API.
- **`World::chain(label, &[names])`, added.** Anchors are given when a system is added, and most
  of the pairs were between systems of two plugins, so ordering them needed an order by name on
  systems already added. A chain orders each name that names a system at plan time after the one
  before it that does; a name that names nothing is skipped, so a plugin names an optional
  neighbour (a world without combat, bots or netcode) in its place. Edges that agree with the
  planned order never change it (Kahn's algorithm picks the smallest key among the ready nodes,
  and the old order still satisfies every edge), pinned by `chaining_in_planned_order_keeps_the_plan`.
- **The list (step 1).** A survey of the whole test suite with the check logging instead of
  panicking found 729 distinct ambiguous pairs: 32 test worlds' own systems, the engine tools'
  session fixture (`pawn_move`, `motion`), and the engine's gameplay worlds. 293 engine pairs ran
  in opposite orders in different worlds, decided by which plugin was installed first: a networked
  server ran `gameplay.checkpoints`, `gameplay.respawn` and `gameplay.weapons` before the physics
  step and an offline world after it; a world with combat put `gameplay.effects` before or after
  the step by insertion. No set of anchors keeps every world's order, so the review rule "each
  resolved order was the insertion order it replaces" could not hold for those pairs. A person
  chose one documented order (2026-12-13).
- **The order.** In `euc_gameplay`'s plugin doc, pinned by the gameplay, combat, weapons, bots,
  behaviour, networked gameplay and networked animation plugins: root motion, bot controllers,
  controllers, warped moves, riders, movement, warped starts; posing, the step; weapons, combat,
  checkpoints, respawn and its records, loudness, sight blockers, bot eyes, perception, squads,
  brains; camera shake, camera, view, saves, animation parameters, LOD pins, evaluation.
  `euc_gameplay_net` places its systems in it (crate doc). Test systems are pinned where they ran.
- **What moved.** No determinism golden and no test expectation. The first order tried had brains
  decide before perception, which moved `euc_behavior`'s `the_budget_picks_what_main_picked`
  digest; perception, squads and brains now run in that order after the step (as a behaviour
  world always ran them) and bots steer from the last tick's decisions, and the digest holds.
  `the_motion_record_is_pinned_around_the_step_and_the_respawns` asks for nothing but the respawns
  between the two record systems, so checkpoints run before the first record.
- **Executor tests.** The tests of the executors' own order of an unordered pair (`spawn_order`,
  `waves`, `parallel`) allow their pairs rather than order them, so they still test the executor.
  `cycle_is_reported_and_a_parallel_run_still_runs` runs a cycle in Parallel and is refused in
  Deterministic.
- **Guide.** `docs/guide/start.md` says a game orders its systems and how.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 9: MARK; built in #1075 (`e1e4f0d1a`). Retro read in the ruling. The one documented tick order replaces 293 engine pairs that ran in opposite orders by plugin install order, so the Review's rule (each resolved order is the insertion order it replaced) could not hold for them; delegated review confirms the order, and no determinism golden or test expectation moved. `deterministic_refuses_an_ambiguity`, `deterministic_refuses_a_cycle`, `parallel_still_runs_an_ambiguity`, `engine_worlds_have_no_ambiguity` and `chaining_in_planned_order_keeps_the_plan` pass, and so does the determinism step. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### ECS-39 A system handed to the kernel before a panic does not start

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ECS-12d | todo |

**Goal.** Filed by `reviews/done-sweep/sweep8-ruling.md` (ECS-12d's read of the executor), at done
sweep 8. The module spec says that after a panic Parallel mode "finishes the systems already
running, whose commands are kept, and starts no more" (ECS-12d). The ready queue stops spawning
once a system panics (`State::stopped`, read in `drain`), but a system that `drain` handed to the
kernel before the panic, and that no thread has started yet, still runs: `run_one` takes its slot
and runs it without reading `stopped`.

**Scope.** `run_one` reads `stopped` when it takes the slot. A job of a stopped segment gives its
claim back, puts its body and prepared run back, and returns without running its system.

**Tests.** In `tests/ready.rs`: two systems with no order between them, both spawned; the first
panics while the second has not started (held behind a gate): the second never runs, its claim is
given back, every body is back, and the panic reaches the caller.

**Done when.** The test above; `cargo test -p euc_ecs --all-features` 20 times in a row;
`cargo run -p xtask -- ci`.

**Review.** No lock held while a system runs; a warm run still allocates nothing (`wave_alloc.rs`).

**Spec.** [ecs.md](../../modules/core/ecs.md) (scheduling, panics); ECS-12d, ECS-26.

### ECS-13 `Relation<R>` and hierarchy v2

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ECS-12a, ECS-17 | done |

**Scope.** Typed relations with maintained reverse indices, wildcard queries over relation targets,
and cascading despawn rules per relation.

**Resolution (delegated review, 2026-10-29).** Typed relations keep their reverse indices on the component hook table. ECS-13 should depend on ECS-17 as well as ECS-12. A person updates the dependency row.

**Ruling (Decision Maker, 2026-12-18, `reviews/ecs13-ruling.md`).** Depends on ECS-12a and ECS-17,
both done; ECS-12a's access model needs nothing new, because relations change only through
`insert`, `remove`, `despawn` and commands and are read by ordinary queries. Split: ECS-13 keeps
relations, the reverse index, despawn policies, wildcard reads and whole-world rollback; world
snapshots are ECS-43 and several targets per kind ECS-44.

- **API.** `DespawnPolicy { Cascade, Orphan, Forbid }`; `RelationKind: 'static` with
  `const NAME: &'static str` (unique per world, orders kinds, ECS-43's column name) and
  `const ON_DESPAWN: DespawnPolicy`; `Relation<R>` (`new(target)`, `target()`), the source's
  component, one target per kind, retargeted with `insert` and dropped with `remove`;
  `Related<R>` (`sources()`), the target's, kept by the engine, sorted by entity index, present
  exactly while it has a source. Both `MUTABLE = false`, default storage, `Clone` (with
  `clone_from` for `Related`), `Copy` (`Relation`), `PartialEq`, `Eq` and `Debug` by hand without
  bounds on `R`. `World::target`, `sources`, `relations_of`, `relations_to`, `register_relation`
  (idempotent); `WorldRollbackSetBuilder::relation`; `EcsError::RelationToSelf` and
  `DespawnForbidden`.
- **Reverse index on the hook table.** `Related<R>` is the reverse index, as `Children` is for
  `ChildOf`, never a world-side map. A kind joins the table at its first store or
  `register_relation` with two entries: `Relation<R>`'s (`check`, `on_insert`, `on_remove` and a
  crate-private relation part: name, policy and monomorphic fn pointers) and `Related<R>`'s (a
  `check` refusing with `EngineMaintained`; a public `remove` is refused too). `insert` learns of
  a relation through a `#[doc(hidden)]` associated item on `Component`, read only in the
  `!T::MUTABLE` branch.
- **Insert.** `check` refuses a dead target (`Dead`) and the source itself (`RelationToSelf`);
  the same target again is `Skip`; a new target unlinks the old, stores, links. Longer cycles are
  allowed. Link and unlink edit `Related<R>` in place by binary search on entity index, never
  cloning the list. A `NAME` another kind in the world uses, or `EntityGuid`/`ChildOf`, panics.
- **Wildcard reads.** No new query machinery: (R, \*) is `Query<(Entity, &Relation<R>)>` with
  `With`/`Without`, the targets of R `Query<(Entity, &Related<R>)>`, one target's sources
  `world.sources::<R>(t)` with `QueryState::get`; (s, \*) and (\*, t) are `relations_of` and
  `relations_to`, the hierarchy first as kind `"ChildOf"`, then the kinds in `NAME` byte order.
  Neither allocates.
- **Despawn policies and order.** `Cascade` despawns each live source, `Orphan` removes
  `Relation<R>` from each (a removal, recorded if tracked), `Forbid` refuses a despawn that would
  leave a live source outside the removed set relating into it, with nothing changed after the
  reservation flush; the walk runs only while a `Forbid` kind is hooked. Per entity: public hooks;
  engine `on_remove` hooks (relation entries in `NAME` order); removal records; mark dead; then,
  depth-first, `Children` in index order, then each kind in `NAME` order with its sources in
  index order; then storage. A dead entity is never revisited. The order does not depend on which
  kind a world met first.
- **Commands, rollback, restores.** Commands apply in queue order, a refused deferred operation is
  dropped like every deferred error, and `insert` flushes reservations before its check.
  `relation::<R>()` adds both types to a whole-world rollback set as built-in ops; a restore copies
  them and runs no hook; a capture refuses an unlisted kind. Until ECS-43 the RON and binary
  restores leave no relations, and the determinism hash does not see them.
- **Hierarchy v2.** `ChildOf`/`Children` stay as they are (19 files in 11 crates use them by name
  and pattern, with a pinned snapshot column and a cycle check). The hierarchy appears in the
  relation API as built-in kind `"ChildOf"` with policy `Cascade`, and its cascade is the first
  step of the one ordered cascade. No crate outside `euc_ecs` changes.
- **Budgets.** Two rows, `bench_relation_link` (relate, retarget and unrelate, 100k sources over
  1,000 targets, per op: ≤ 150 ns, hard limit 300 ns) and `bench_relation_cascade_despawn`
  (1,000 targets with 100 `Cascade` sources each, 101k entities: ≤ 3 ms, hard limit 6 ms), with
  empty samples and qa-lead sign-off delegated to the ruling. `bench_despawn_batch` and
  `bench_despawn_tracked` stay within tolerance.

**Built (review).** As ruled, with these choices:
- **Files.** New `src/relation.rs` (kinds, entries, link, unlink, cascade, orphan, the `Forbid`
  walk, the reads); `src/lib.rs` (`Component::RELATION`, `#[doc(hidden)]`, an
  `Option<fn(&mut World)>` that registers the kind; `insert` and `remove` read it only when
  `!T::MUTABLE`; `despawn` runs the walk and the policies; `EcsError`; a crate-private
  `write_in_place` that `get_mut` now calls after its mutability check); `src/guid.rs`
  (`ComponentHooks` gains `relation: Option<RelationEntry>`, `None` on the engine's three entries
  and the public ones); `src/world_rollback.rs` (`relation::<R>()`; `bind` keeps built-in ops a
  builder adds; a capture names an unlisted kind as `Relation<NAME>`). `ChildOf`, `Children`,
  their hooks, check, column and MSNP version are unchanged.
- **Table order.** A kind's two entries go after the engine's three and before the public
  entries, among the kinds in `NAME` byte order, so `run_remove_hooks` unlinks kinds in that order
  and `relations_of`, `relations_to` and the cascade read the table in that order.
- **World fields.** Two flags only, `relation_kinds` (a world without a kind pays one branch per
  despawned entity) and `forbid_kinds` (the walk's branch); no relation state outside
  `Related<R>`.
- **Cascade.** A dying entity's sources are copied kind by kind before it is marked dead (only
  kinds with a source, so an entity with none allocates nothing), then applied after its
  `Children`. A `Forbid` kind's sources are left to the cascade that reaches them: the walk showed
  each is inside the despawn. The `Forbid` walk builds the set with a `BTreeSet` of indices and
  reports the first offending source by target index, then kind name, then source index.
- **Deviation.** `EcsError::DespawnForbidden`'s source field is `source_entity`, not `source`:
  `thiserror` treats a field named `source` as the error's cause and does not build for a `u64`.
  The relation part holds no `TypeId` of `Related<R>` (nothing reads it); `cascade` is one
  non-generic function, as despawning a source does not depend on its kind.
- **Benches** (`tests/bench.rs`, smoke runs at 10,000 sources and 100 × 100 in
  `fixtures_run_in_smoke_mode`). On a cloud container, release: `bench_relation_link` 188 ns per
  op (target 150, hard limit 300), `bench_relation_cascade_despawn` 12.1 ms (hard limit 6 ms; on
  the same container `bench_despawn_batch`, 100k plain despawns, is 11.7 ms against its 4 ms hard
  limit, so the miss is the container's, as ECS-30 records for the other despawn rows; not yet
  run on the console-baseline machine). `bench_despawn_batch` 11.53 ms before and 11.72 ms after
  (+1.6%), `bench_despawn_tracked` 14.31 ms before and 13.87 ms after (−3.1%), both within the 5%
  tolerance. Rows in `verify/baselines/reference/euc_ecs.json` with empty samples, from
  `budgets-sync --write`.

**Tests.** `tests/relations.rs`: `relate_sets_target_and_reverse_index`,
`retarget_moves_source_between_targets`, `removing_relation_unlinks_target`,
`same_target_again_is_a_no_op`, `sources_are_sorted_by_index`, `dead_and_self_targets_are_refused`,
`related_cannot_be_inserted_or_removed`, `duplicate_kind_name_panics`, `reserved_kind_names_panic`,
`despawning_source_unlinks_target`, `cascade_despawns_sources_depth_first` (order pinned by removal
records), `orphan_removes_relation_from_sources`, `forbid_refuses_despawn_with_world_unchanged`,
`forbid_allows_sources_inside_the_despawn`, `deferred_forbidden_despawn_is_dropped`,
`mutual_cascade_terminates`, `hierarchy_cascades_before_relations`,
`kinds_cascade_in_name_order_whatever_first_met` (equal free lists and next ids),
`wildcard_queries_over_targets`, `relations_of_and_to_list_every_kind`,
`commands_relate_reserved_entities`, `relations_same_under_both_executors` (Deterministic; Parallel
at 1, 2 and 8 workers; equal binary snapshots and relation lists),
`world_rollback_restores_relations`, `snapshot_restore_leaves_no_relations`. `compile_fail`
doctests for `get_mut` of `Relation<R>` and `Related<R>`. `tests/relations_alloc.rs`: 200 warm
retargets between two targets that each keep a source, and the four reads, make 0 allocations.
Unchanged and passing: `child_despawn_cascades`, `world_without_hierarchy_snapshots_as_before`,
`only_hooked_types_join_the_hook_table`, `tests/hooks.rs`, `tests/world_rollback.rs`; `cargo test`
for `euc_script`, `euc_vfx` (with `tests/attach.rs`), `euc_netcode`, `euc_animation`,
`euc_physics` and `euc_anticheat`.

**Still open.** Several targets per kind (ECS-44); world snapshots carry relations since ECS-43. The
benches have not run on the console-baseline machine. The full `cargo run -p xtask -- ci` is for
review. No crate uses relations yet.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs --all-features`; `cargo test` for `euc_script`, `euc_vfx`,
`euc_netcode`, `euc_animation`, `euc_physics` and `euc_anticheat`; `cargo run -p xtask -- ci`.

**Review.** No reverse index outside `Related<R>`, and no relation special case outside the hook
table and the one cascade. Order is by `NAME` and entity index only. An unhooked or mutable
insert costs what it did. No new `unsafe`, crates or settings.

**Spec.** [What to build](../../modules/core/ecs.md#what-to-build) item 13, [Evolution path](../../modules/core/ecs.md#evolution-path) v3.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1113. On a container `bench_relation_cascade_despawn` is over its 6 ms hard limit (12.1 ms when built; 8.6 ms at `5221c13d9`, after ECS-45) and `bench_relation_link` over its 150 ns target (188, now 160 ns; hard limit 300); both reference runs are carried to VER-20. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### ECS-14 v3: GPU-mirrored columns and shard handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | ECS-13 | todo |

**Scope.** Columns mirrored to GPU buffers for the GPU scene and crowds; entity handoff between
server shards; a flagship-scale soak (2M entities, 1 hour, no budget violations).

**Spec.** [Evolution path](../../modules/core/ecs.md#evolution-path) v3.

### ECS-15 Move the `ecs_*` agent surface into `euc_ecs`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | done |

**Scope.** The `ecs_*` tools lived in `euc_engine_mcp/src/sessions.rs` (`EcsSurface`). Move them into `euc_ecs`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. `euc_ecs` is at L0 like `euc_agent_surface`, so the move needs the peer edge `("euc_ecs", "euc_agent_surface")` in `engine/layers.ron`, a protected file whose change goes to the protected-file review first. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_ecs --features tools`; `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Notes (implementer).** The protected-file review approved the peer edge `("euc_ecs", "euc_agent_surface")` in `engine/layers.ron` on 2026-10-25 (PR #174). The surface is `euc_ecs/src/agent_surface.rs`: `EcsSurface::new(Arc<dyn SessionAccess>, Arc<[ComponentType]>)`, with the entity cap a constructor setting (`max_entities`, default 10,000; the host sets its own beside `MAX_SESSIONS`). `euc_engine_mcp::EcsSurface(SharedSessions)` stays a thin wrapper that hands it the sessions' component types; replacing it with a re-export and a host helper, as KERN-14 did, is a later tidy-up. Tool names, schemas and versions are unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A1, with the Done when line added; record `reviews/done-sweep/ECS-15.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### ECS-16 `ChildOf` on the hook table

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-09 | done |

**Goal.** `ChildOf`/`Children` upkeep runs on the ECS-09 hook table, so re-parenting and removing
`ChildOf` unlink the old parent, the hierarchy can never hold a dead, self or cyclic parent, and
world snapshots (RON, MSNP, hot swap) carry it.

**Read first.** `reviews/ecs09-design-decision.md` 3.2, 3.4 and 6.2; `reviews/ecs16-expansion-review.md`;
module spec What to build items 13 and 15; `src/lib.rs` (`insert`, `insert_hooked`, `remove`,
`despawn`, `link_child`, `unlink`, `snapshot_ron`, `restore_ron`, `restore_ron_known`,
`restore_entity_state`, `schema_hash`); `src/guid.rs` (`ComponentHooks`, `GUID_HOOKS`,
`guid_column`, `check_guid_column`); `euc_vfx/tests/attach.rs`; `euc_script/src/plugin.rs`
(`swap_to`).

**Change.** `src/lib.rs`, `src/guid.rs` (or a new `src/hierarchy.rs` beside it), `src/tests.rs`,
`euc_script/src/tests.rs` (one test); docs below.

**API.**

```rust
/// Parent link. Immutable: re-parent with `World::insert`, unparent with `World::remove`.
/// Despawning the parent despawns the child. A dead parent, the entity itself or one of its
/// descendants is refused.
pub struct ChildOf(pub Entity);            // Component, MUTABLE = false
/// Maintained by the engine from `ChildOf`, sorted by entity index (an order for determinism
/// only). Immutable; a public insert is refused; do not remove it.
pub struct Children(pub Vec<Entity>);      // Component, MUTABLE = false
pub enum EcsError {
    // …
    HierarchyCycle { child: u64, parent: u64 },
    EngineMaintained(&'static str),
}
```

**Steps.**
1. `ChildOf` and `Children` set `MUTABLE = false`.
2. `CHILD_OF_HOOKS`, registered by `TypeId` in `World::new` after `EntityGuid`'s:
   - `check`: a dead parent gives `Dead(parent bits)`; the entity itself or any `ChildOf`
     ancestor of the new parent equal to the entity gives `HierarchyCycle`; an equal `ChildOf`
     already held gives `Skip`; otherwise `Store`.
   - `on_insert`: `link_child`; `on_remove`: `unlink` (returns at once when the parent is dead,
     as during a cascade); no `reset`.
3. `CHILDREN_HOOKS`, third: `check` always gives `EngineMaintained("Children")`. `link_child` and
   `unlink` keep writing through `insert_inner`.
4. `link_child` inserts by binary search on entity index; `unlink` removes by search.
5. Remove the `downcast_ref::<ChildOf>` from `insert`, the `parent` argument from
   `insert_hooked`, and the parent read and trailing `unlink` from `despawn`. `despawn` keeps
   its cascade: read `Children`, run remove hooks, mark dead, despawn children in order, then
   `remove_from_storage`.
6. Snapshot column, as ECS-09 6.2 does for guids: a built-in `"ChildOf"` column, second after
   `EntityGuid`'s, written exactly when a live entity holds a `ChildOf`; rows are the parent's
   `to_bits` as 16 lowercase hex digits; `schema_hash` includes `"ChildOf"` at that position
   exactly when written; not a codec; the name is reserved (`register_reflect`/
   `register_reflected` of another type under it is refused as `EntityGuid`'s is).
7. Restore (`restore_ron`, `restore_ron_known`, `restore_binary`): decode and validate the
   column before anything changes (parent alive in the snapshot header, not itself, no cycle;
   else `EcsError::Snapshot`, world unchanged); after the guid restore, insert each row through
   the hooked `insert` in entity index order. `restore_ron_known` never skips it and counts it.
   MSNP stays version 1.

**Tests.**
- `reparent_moves_child_between_parents`, `removing_childof_unlinks_parent`.
- `despawning_old_parent_after_reparent_keeps_child`, and the same after a remove (both fail on
  `eb5352c`).
- `same_parent_again_is_a_no_op`: no change tick, `Children` untouched.
- `children_are_sorted_by_index`: linked in reverse order.
- `dead_self_and_cyclic_parents_are_refused`: `Dead`, `HierarchyCycle` for self and for a
  grandchild; the world unchanged after each.
- `children_cannot_be_inserted`: `EngineMaintained`; `get_mut::<Children>` and
  `get_mut::<ChildOf>` are `compile_fail` doctests.
- `hierarchy_survives_snapshot_round_trip`: RON and MSNP, three levels, a re-parent and a
  remove before the snapshot, restored into a fresh world: equal `Children`, the cascade works,
  and snapshotting again gives identical bytes.
- `hierarchy_survives_restore_ron_known`: the hot-swap path keeps the links.
- `world_without_hierarchy_snapshots_as_before`: the `blake3` of a no-hierarchy world's MSNP is
  pinned and unchanged; a world whose links were all removed snapshots like one that never had
  any.
- `restore_refuses_bad_childof_column`: a dead parent, a self parent and a two-entity cycle each
  give `EcsError::Snapshot` with the world unchanged.
- `euc_script`: `swap_keeps_parent_links`: a plugin swap over a world with a hierarchy keeps it.
- Unchanged and passing: `child_despawn_cascades`, `tests/guid.rs`, `euc_vfx` `tests/attach.rs`.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs -p euc_script -p euc_vfx`; `cargo run -p xtask -- ci`; the
module spec's Implementation status, Snapshots item and `ChildOf`/`Children` sketch notes, and the
ECS row in `progress.md`, are updated.

**Review.** No `ChildOf` special case remains outside the hook table. A live world can always
restore its own snapshot. No guid remapping in world snapshots. `Children` order is entity index
order. No new `unsafe`, settings or crates.

**Built (2026-11-06).** `src/hierarchy.rs` holds `CHILD_OF_HOOKS` and `CHILDREN_HOOKS`
(registered after `EntityGuid`'s in `World::new`), `link_child` and `unlink` (binary search on
entity index), and the built-in `ChildOf` column: `child_of_column`, `check_child_of_column`
(alive parent of the right generation, not itself, and a linear walk that finds cycles) and
`restore_child_of`. `insert`, `insert_hooked` and `despawn` lost their `ChildOf` special cases.
A public `remove::<Children>` is refused with `EngineMaintained` as well (review C2); the
engine removes it through a crate-private `remove_inner`. `EcsError` gains `HierarchyCycle` and `EngineMaintained`. `register_reflect` and
`register_reflected` refuse the name `ChildOf` as they do `EntityGuid`. The no-hierarchy MSNP pin
(`world_without_hierarchy_snapshots_as_before`) was taken on the pre-ECS-16 code and is
unchanged. `Children` is removed with the last child, so it is present exactly when a parent
has a child, in a live world and a restored one alike. The two `compile_fail` doctests are
written like `EntityGuid`'s (a bare call, not `let _ =`) for consistency with `EntityGuid`'s;
both forms fail with `E0080` ("this component is immutable") under the default profile and
`debug=0` (checked in review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A1; record `reviews/done-sweep/ECS-16.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ECS-17 Public component hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-16 | done |

**Scope.** The sketch's public hooks (`on_add`, `on_insert`, `on_replace`, `on_remove` with a
`HookContext`: entity, component id, a world view, a `Commands` for deferred structural changes),
compiled into the ECS-09 table so engine and game hooks share one dispatch. Decide and document:
hooks are infallible (refusal stays an engine-internal `check`), the order between engine and
game hooks, no re-entrancy, deterministic order, and the cost when unused. Make `MUTABLE` part of
the derive once `euc_ecs_macros` exists. ECS-09 hooks only immutable types and skips the table
for mutable ones at compile time; a game hook on a mutable component needs a per-type flag the
derive sets (for example a `HOOKED` const) so unhooked types still pay nothing. Observers stay out
of scope. A person reviews the public
API. Tests: hook order across replace and despawn cascades; hooks under both executors give the
same snapshot; a `compile_fail` for structural changes made directly in a hook.
A hooked mutable type cannot go in a `RollbackSet`: `RollbackSetBuilder::with` adds
`!T::HOOKED` to its `const` assert, because a column restore runs no hooks (ECS-10).

**Spec.** Public API sketch (`Component`); `reviews/ecs09-design-decision.md` 3.

**Built (2026-12-10).** `Component` gains `const HOOKED: bool = false` and four infallible hook
functions with empty defaults, `on_add`, `on_insert`, `on_replace` and `on_remove`, each taking
a `HookContext { entity, component: Option<ComponentId>, world: &World, commands: Commands }`
(`src/hooks.rs`). `euc_ecs_macros` does not exist yet, so `HOOKED` is set by hand; the derive
sets it once the crate lands. Dispatch: `insert` and `remove` call `insert_public` and
`remove_public` only when `T::HOOKED`, a constant, so an unhooked type pays nothing (pinned by
`only_hooked_types_join_the_hook_table`). A hooked type joins the ECS-09 table the first time it
is stored, as an entry whose only field is `despawn` (`on_replace` then `on_remove`), so a
despawn reaches it through the same table as the engine's hooks. Decisions, for the person's
review of the public API: (1) hooks are infallible; refusal stays the engine's `check`.
(2) Order: a new value runs `on_add` then `on_insert` after the store; a replace runs
`on_replace` with the old value stored, then the store, then `on_insert`; a remove runs
`on_replace` then `on_remove` with the value still stored; a despawn runs, for the entity and
then each cascaded child (pre-order), every public type's `on_replace` and `on_remove` before the
engine's own remove hooks, so a game hook sees the guid index and the hierarchy intact. Public
types run in `std::any::type_name` order (stable within one build), so a restored world runs
them as the world it came from did. (3) No re-entrancy: the world is `&World`, so a structural
change made directly in a hook does not build (`compile_fail` on `HookContext`); hook commands
apply when the outermost `insert`, `remove` or `despawn` returns, in queue order, and commands
those trigger queue behind them. (4) In-place writes (`get_mut`, `&mut T`) run no hooks.
(5) A snapshot restore (`restore_ron`, `restore_binary`, `restore_ron_known`) runs no public
hooks; the type still joins the table, so a later despawn runs them
(`a_restored_world_despawns_with_its_hooks`). (6) `RollbackSetBuilder::with` refuses a hooked
type at compile time (`compile_fail`). Tests in `tests/hooks.rs`: hook order across insert,
replace and remove; a despawn cascade with game hooks before the engine's; name order across
types whatever the insert order; commands applied after the operation; restores; and the same
snapshot under `Deterministic` and `Parallel` with 1, 2 and 8 workers. No new settings, crates
or `unsafe`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 3: MARK; built in #988 (`c048aecb2`); the person review of the public API (decisions 1 to 6) given in the ruling, and its code-pin rows accepted (qa-lead, delegated); on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.


### ECS-18 Guid minting and derivation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | ECS-09 | done |

**Goal.** Runtime guids that are minted deterministically and never re-issued, and instance guids derived the same way on every platform for as long as the format lives, so that saves, level instances, prefabs and server handoff share one identity scheme with no collisions between namespaces.

**Read first.** Module spec What to build item 20 and its Resolution notes; `reviews/ecs09-design-decision.md` 7; `reviews/ecs18-expansion-review.md` (binding: rulings, golden vectors, minter id rules).

**API.**

```rust
impl EntityGuid {
    pub const RUNTIME_BIT: u64 = 1 << 63;
    /// BLAKE3 `derive_key` context for `derive` v1. Public, not a secret. Never changes.
    pub const DERIVE_V1_CONTEXT: &'static str = "eucalyptus 2026 euc_ecs EntityGuid::derive v1";
    pub const fn is_runtime(self) -> bool;
    /// Tools only: bits from OS entropy, bit 63 cleared; None for 0 (draw again).
    pub fn authored_from_bits(bits: u64) -> Option<EntityGuid>;
    /// v1, forever: blake3::derive_key(DERIVE_V1_CONTEXT, instance LE ‖ local LE), first 8 bytes
    /// LE, bit 63 cleared, 0 mapped to 1. Total. Not commutative. Nest as
    /// derive(derive(outer, inner_instance), local). Not a security primitive.
    pub fn derive(instance: EntityGuid, local: EntityGuid) -> EntityGuid;
}

/// Mints RUNTIME_BIT | minter_id << 40 | counter. Not in world snapshots: its owner saves it.
#[derive(Debug)] // not Clone, Default or serde
pub struct GuidMinter { /* minter_id: u32, next: u64 */ }
impl Resource for GuidMinter {}
impl GuidMinter {
    pub const MAX_MINTER_ID: u32 = (1 << 23) - 1;
    pub const COUNTER_END: u64 = 1 << 40;
    pub fn new(minter_id: u32) -> Result<Self, EcsError>;            // InvalidGuidMinter
    pub fn mint(&mut self) -> Result<EntityGuid, EcsError>;          // GuidMinterExhausted, never wraps
    pub fn minter_id(&self) -> u32;
    pub fn state(&self) -> GuidMinterState;
    pub fn from_state(state: GuidMinterState) -> Result<Self, EcsError>; // next in 0..=COUNTER_END
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidMinterState { pub minter_id: u32, pub next: u64 }
// EcsError gains GuidMinterExhausted { minter_id: u32 } and InvalidGuidMinter { minter_id: u32, next: u64 }.
```

`blake3` moves from `[dev-dependencies]` to `[dependencies]` of `euc_ecs` at the workspace pin. The world still never mints: `world.assign_guid(e, minter.mint()?)`. `GuidMinter`'s rustdoc carries the review's minter id table (0: a save lineage's local authority; `1..=2²³−1`: online services, title-wide unique, durable owner, never re-issued), the crash rules (the save stores the state atomically with the entities; services persist a reserved high-water mark before minting into it), the rewind rule (restore a `state()` taken beside the snapshot only while nothing minted after it has escaped), and "clients never mint". No settings.

**Tests.** In `tests/guid.rs`:

- `derive_golden_vectors`, with the eight rows of the review's 3.6. A mismatch is a stop-and-report, never a paste.
- `derive_never_sets_runtime_bit_or_zero`, over 100k seeded `euc_math` pairs.
- `derive_is_not_commutative_and_nests`.
- `minter_is_deterministic_and_resumes_from_state`.
- `minter_resumes_from_reserved_mark_without_reissue`.
- `minter_refuses_to_wrap`: it mints the last value, then refuses, and the state is unchanged.
- `exhausted_state_round_trips_and_refuses`.
- `minter_rejects_bad_ids_and_states`.
- `authored_from_bits_clears_runtime_bit_and_refuses_zero`.
- `minted_guids_never_collide_with_authored`: every minted guid `is_runtime`, derived and authored ones do not, and `assign_guid` takes both.

Also a crate-private unit test that the finishing step maps `[0; 8]` and `0x8000_0000_0000_0000` (LE) to 1.

**Done when.** `cargo test -p euc_ecs`; `cargo run -p xtask -- ci`.

**Review.**

- The derivation matches the golden vectors, which were computed outside the implementation. `derive` is never edited: a `derive_v2` comes only with a format-version bump in every consumer that derives again at load.
- No entropy, clock or RNG in `euc_ecs`. No `deny.toml`, `layers.ron` or snapshot format change.
- Docs:
  - a Resolution note (delegated review, 2026-11-06) under What to build item 20, with the layout, derive v1 and the minter rules;
  - one line in GAME-31's Scope ("The save owns minter id 0 and writes `GuidMinter::state()` in the same save as the entities (ECS-18); the migration refuses an old `save_id` with bit 63 set as damaged.");
  - the spec's Implementation status and Still to do;
  - the `progress.md` ECS row and its P3 line.
- A person reviews the new public API.

**Spec.** What to build item 20; `reviews/ecs09-design-decision.md` 7.1; `reviews/ecs18-expansion-review.md`.

**Built (2026-11-06).** `src/guid_mint.rs` holds `EntityGuid::RUNTIME_BIT`, `DERIVE_V1_CONTEXT`,
`is_runtime`, `authored_from_bits` and `derive` (BLAKE3 `derive_key`, finished by the
crate-private `finish_derived`), and `GuidMinter` with `GuidMinterState`. `EcsError` gains
`GuidMinterExhausted` and `InvalidGuidMinter`, and `EngineMaintained`'s message now says
"inserted or removed" (ECS-16 refuses both). `blake3` moved to `[dependencies]` at the workspace
pin. All eight golden vectors from the review matched the implementation on the first run. The
new public API (`GuidMinter`, `GuidMinterState`, `derive`, `authored_from_bits`, the error
variants) was reviewed (delegated, Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A3.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A3, with the public API reviewed (delegated); record `reviews/done-sweep/ECS-18.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ECS-19 Removal records by component id

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-11 | done |

**Goal.** A caller that knows components only by `ComponentId` can list the entities that lost them
since a change tick, in removal order, without scanning entities and with a fixed memory cost, and
is told, never silently, when records it needs are gone. Replication's gatherer is the first user.

**Read first.** `reviews/ecs19-expansion-review.md`; `reviews/ecs11-expansion-review.md` Q3;
replication spec Interface requests (ecs), Delta encoding (presence mask), Events, RPCs and
ordering (event stream) and Server tick pipeline step 1; module spec
[Change detection](../../modules/core/ecs.md#change-detection); ECS-11's Built note; `src/lib.rs`
(`WorldDesc`, `EcsError`, `remove`, `remove_inner`, `insert_hooked`, `despawn`,
`remove_from_storage`, `change_window`, `changed_since`, `advance_change_tick`,
`restore_entity_state`, `restore_column`, `ensure_existing`); `src/guid.rs` (`run_remove_hooks`,
`holds`); `src/hierarchy.rs` (`unlink`); `src/storage.rs` (`SparseSet::remove`,
`Archetype::contains`); `tests/changed_alloc.rs`; `tests/bench.rs` (`bench_despawn_batch`).

**Change.** `src/lib.rs` (or a new `src/removals.rs`), `src/tests.rs`, a new `tests/removals.rs`, a
new `tests/removals_alloc.rs` (`harness = false`, a `[[test]]` entry in `Cargo.toml`),
`tests/bench.rs`, `ecs.settings.ron`; docs below.

**API.**

```rust
pub struct WorldDesc {
    pub kind: WorldKind,
    /// Removal records the world keeps, shared by every tracked component
    /// (`ecs.removal_log_capacity`). Clamped to 64..=1_048_576. Default 65_536.
    pub removal_log_capacity: u32,
}

/// One record from [`World::removals_since`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Removal {
    pub entity: Entity,          // with the generation it had
    pub component: ComponentId,
}

#[non_exhaustive]
pub enum EcsError {
    // …
    /// Records after `since` may have been dropped: the log overflowed, the world was restored,
    /// or tracking started after `since`. Records are complete from change tick `horizon`.
    #[error("removal records are complete only after change tick {horizon}; resync from the world")]
    RemovalsLost { horizon: u64 },
    /// This world does not track removals of the component, or does not know the id.
    #[error("removals of component {0:?} are not tracked; call World::track_removals at bind time")]
    RemovalsUntracked(ComponentId),
}

impl World {
    /// Starts recording removals of `component` from the current change tick. Idempotent. An id
    /// this world has not registered changes nothing and returns false. The first call reserves
    /// the whole log.
    pub fn track_removals(&mut self, component: ComponentId) -> bool;
    /// The entities, with the generation they had, that lost `component` through `remove` or
    /// `despawn` after change tick `since`, in removal order. Allocates nothing and does not move
    /// the change tick.
    pub fn removed_since(&self, component: ComponentId, since: u64)
        -> Result<impl Iterator<Item = Entity> + '_, EcsError>;
    /// Every tracked removal after `since`, in removal order: one pass for a reader of many
    /// components.
    pub fn removals_since(&self, since: u64)
        -> Result<impl Iterator<Item = Removal> + '_, EcsError>;
    /// Whether the live `entity` holds `component`. False for a dead entity or an unknown id.
    pub fn has_component(&self, entity: Entity, component: ComponentId) -> bool;
}
```

**Steps.**
1. The log is one ring per world: a `VecDeque` of `{ entity, component, stamp: u64 }` (24 B), a
   `horizon: u64` (0 at creation), `tracked_from` per `ComponentId` (`None` while untracked), the
   latest `tracked_from`, a sorted `(TypeId, ComponentId)` list of tracked types, the tracked
   sparse components in ascending `ComponentId`, and, per archetype, its tracked `ComponentId`s in
   ascending order (filled lazily, up to the world's archetype count, on the first despawn that
   needs one, and cleared when tracking changes or a restore rebuilds the archetypes). A
   world that never tracks allocates none of it. The first `track_removals` reserves
   `removal_log_capacity` records.
2. Recording pushes `(entity, id, change_tick())`. At capacity it first pops the oldest record and
   sets `horizon` to its stamp. Recording never moves the change tick and never allocates.
3. Where it records, always after the component's remove hook and before its storage is dropped:
   - `remove_inner`, only when the entity held the component. With nothing tracked this costs one
     branch. Otherwise it searches the tracked-type list.
   - `despawn`, after `run_remove_hooks` and before the entity is marked dead and before the
     cascade: one record per tracked component the entity holds, in ascending `ComponentId`,
     from its archetype's list merged with the tracked sparse components it holds. One entity's
     records are contiguous, and a cascade is pre-order (parent, then each child's subtree in
     `Children` order). A removal a hook triggers (a parent's `Children`) comes before the removal
     that triggered it.
   - Nothing else records: not an `insert` that replaces a value (re-parenting included), not the
     remove of an absent component, not a `remove` or `despawn` of a dead entity, not a restore,
     and not `restore_column`.
4. Reads. `removed_since` on an untracked or unknown id gives `RemovalsUntracked`. The effective
   horizon is `max(horizon, tracked_from[id])` for `removed_since` and `max(horizon, latest
   tracked_from)` for `removals_since`. A `since` below it gives `RemovalsLost { horizon:
   effective }`. Otherwise the reads yield the records with `stamp > since`, found by
   `partition_point` (stamps never decrease in the log), in log order, and `removed_since`
   filters by id. Stamps are `u64` and compared exactly. ECS-11's 2^31 window is for truncated
   `u32` column stamps and does not apply. A `since` at or after `change_tick()` yields nothing.
5. `restore_entity_state`, once its checks pass, clears the log and sets `horizon =
   change_tick()`. Tracking is kept, and the archetype lists are rebuilt with the archetypes.
   `restore_column` leaves the log alone. The log is not in snapshots, and `euc_verify` does not
   hash it.
6. `has_component`: the registry entry's `TypeId`, then `holds`.
7. `EcsError` becomes `#[non_exhaustive]`. The `WorldDesc` field defaults to 65,536 and `World::new`
   clamps it into range.
8. The doc comment on `removals_since` gives the reader loop and its rules:

   ```ignore
   let now = world.advance_change_tick();
   match world.removals_since(last) {
       Ok(records) => for r in records { /* presence decides: world.has_component(r.entity, r.component) */ }
       Err(EcsError::RemovalsLost { .. }) => resync_from_world(),
       Err(other) => return Err(other),
   }
   for e in world.changed_since(id, last) { /* … */ }
   last = now; // also after a resync: never `horizon`
   ```

   - One `last` serves `changed_since` and both removal reads.
   - An entity that loses a component and regains it after `since` appears in both reads, and
     presence decides.
   - A record of another generation is another entity, and a record for an entity the reader never
     saw is ignored.
   - A world that restores every frame and tracks removals makes its readers resync every frame.
     Rollback's column restores do not.
9. Bench and docs.

**Tests.** In `tests/removals.rs` unless noted:
- `removed_since_reports_remove_and_despawn`: a table and a sparse component; entities come back
  with the generation they had, in removal order, including removals applied from `Commands` at a
  sync point.
- `despawn_records_in_id_order_and_cascade_pre_order`: tracking a table component, a sparse one,
  `ChildOf` and `Children`; despawning a parent with two children and a grandchild gives the exact
  sequence. The parent's `Children` is recorded once, each child's `ChildOf` once.
- `root_despawn_records_parents_children_first`: despawning the last child of a live parent records
  the parent's `Children` before the child's own records.
- `reparent_is_not_a_childof_removal`: re-parenting records no `ChildOf`. The old parent's `Children`
  is recorded when that was its last child.
- `untracked_or_unknown_is_an_error`: `RemovalsUntracked` for both. `track_removals` returns false for
  an unknown id and true, idempotently, for a known one.
- `reader_loop_sees_each_removal_once`: several passes of the loop above; every removal is reported
  exactly once, and the reads leave `change_tick()` unchanged.
- `remove_then_reinsert_shows_in_both`: in `removed_since` and in `changed_since`, and
  `has_component` is true.
- `nothing_is_recorded_for_absent_dead_or_replaced`: removing an absent component, removing from and
  despawning a dead entity, and an `insert` over a value.
- `reused_index_is_another_entity`: despawn, reuse of the index, insert and remove: two records,
  unequal, and `has_component` is false for the old generation.
- `overflow_reports_lost_then_resync_continues`: capacity 64; the error carries the stamp of the last
  dropped record; after a resync and `last = now`, later reads are complete.
- `late_tracking_starts_at_its_tick`: a `since` before the call is `RemovalsLost` for that component
  and for `removals_since`. Another component's `removed_since` is unaffected, and a `since` at or
  after the call is complete.
- `restore_clears_the_log`: for `restore_ron`, `restore_ron_known`, `restore_binary` and
  `restore_entities`, a reader from before the restore gets `RemovalsLost`, tracking is kept, and
  later removals are recorded. A refused restore leaves the log intact. `restore_column` leaves it
  intact. A world that tracks snapshots byte for byte as one that does not.
- `removals_since_matches_a_model`: seeded `euc_math` RNG removes, inserts and despawns over table
  and sparse storage with a hierarchy. The records equal a model built from the same operations,
  `removed_since` equals the filtered `removals_since`, and two worlds from the same seed give
  identical sequences.
- `removal_stamps_past_u32_are_exact` (in `src/tests.rs`): the change tick set just below 2^32;
  removals on both sides are reported exactly. A `since` more than 2^31 behind with a complete log
  gives exact records, while `changed_since` reports every holder.
- `removals_alloc` (`tests/removals_alloc.rs`, `harness = false`): the same remove and despawn
  workload, including overflow of a 64-record ring, makes the same number of allocations in a world
  that tracks every component as in one that tracks none, and iterating both reads allocates
  nothing.
- `bench_despawn_tracked` (ignored): `bench_despawn_batch`'s fixture with all five components
  tracked, with a 10,000-entity smoke run in `cargo test`.

**Settings.** `ecs.removal_log_capacity` (new, not live):

```ron
        (
            key: "ecs.removal_log_capacity",
            name: "Removal log size",
            help: "How many removal records a world keeps for readers such as replication, shared by every tracked component. A reader that falls further behind resyncs; each record takes 24 bytes.",
            section: "Change detection",
            kind: Int(min: 64, max: 1048576),
            default: 65536,
            unit: "records",
            scope: Game,
            restart: true,
            phase: 3,
            spec: "Change detection",
        ),
```

**Done when.** `cargo test -p euc_ecs`; `cargo test -p euc_script -p euc_verify -p euc_replication`
unchanged; `cargo run -p xtask -- ci`. The module spec is updated:
- Implementation status;
- Change detection gains the removal-log rules (one ring per world, opt-in tracking, records after
  the hook, ascending `ComponentId` within a despawn, pre-order cascade, exact `u64` stamps,
  `RemovalsLost` and the resync, cleared by whole-world restores);
- Performance budgets gain the `bench_despawn_tracked` row;
- Still to do drops ECS-19 and adds that `ecs.removal_log_capacity` is not live until worlds are
  built from a game's resolved settings.

The ECS row in `progress.md` and replication's ECS hooks line are updated too.

**Review.** Checks for the reviewer:
- One ring per world, bounded by the setting, and nothing lost silently: overflow, restore and late
  tracking all give `RemovalsLost`.
- An untracked id is an error.
- A world that tracks nothing pays one branch per remove and despawn and allocates nothing.
  Recording allocates nothing (differential test).
- Order is removal order and the same history gives the same records.
- Stamps are `u64` and compared exactly.
- No `TypeId` order reaches a result.
- No new `unsafe` or crates, and one new setting, not live.

**Built (2026-11-06).** `src/removals.rs` holds the log (`RemovalLog`, boxed in `World::removals`,
`None` until the first `track_removals`), `Removal`, `track_removals`, `removed_since`,
`removals_since`, `has_component` and the crate-private record points. `remove_inner` and `despawn`
each test `self.removals.is_some()` and nothing more when nothing is tracked. The per-archetype
tracked lists fill lazily, up to the world's archetype count, on the first despawn that needs one,
and are cleared when tracking changes or a restore rebuilds the archetypes; so the differential
allocation test runs its workload once to warm up and counts the second run (3,951 allocations in
both worlds). `removals_since` on a world that tracks nothing yields nothing: it takes no id to name
in `RemovalsUntracked`. `holds` in `src/guid.rs` became `pub(crate)` for `has_component`. Tests:
`tests/removals.rs` (13), `tests/removals_alloc.rs`, `removal_stamps_past_u32_are_exact` in
`src/tests.rs`, and `bench_despawn_tracked` with a 10,000-entity smoke run in
`fixtures_run_in_smoke_mode`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-a.md` A5, with the qa-lead's `bench_despawn_tracked` baseline sign-off cited from `reviews/ecs19-pr324-review.md`:95; record `reviews/done-sweep/ECS-19.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ECS-20 Skip unchanged stamp blocks in change iteration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | ECS-11 | todo |

**Scope.** Each table column keeps, per block of rows matching its 16 KB chunk, the newest changed
stamp in the block; sparse sets keep the same per fixed block of dense slots. A write stores the
writer's tick with a plain relaxed store (one writer per column at a time, ticks only move on, so it
is never older than any stamp in the block): one extra store per `get_mut`, one per block a `&mut T`
query fetch enters. Row moves and restores take the newer of the two; swap-remove never lowers it,
so it stays an upper bound. `changed_since` (and ECS-19's reader if it scans) skips a block whose
summary is not newer than `since` under ECS-11's tick window; a wrapped summary only stops a skip.
Gate: a new dormancy-heavy budget row (500k holders, 1% changed, clustered in 5% of blocks) shows
the skip, `bench_changed_since` does not regress, and change-detection overhead (`bench_change_ticks`,
`bench_iter_simple`) stays within the module spec's budgets. Start it when replication's P6 or P7
fixtures, or the 500k server shard, put the gather near its budget.

**Spec.** Module spec Change detection and Performance budgets; replication spec Performance budgets
(P6, P7) and Interest management (dormancy); ECS-11 and `reviews/ecs11-pr319-review.md`.

### ECS-21 World snapshots carry entity references and allocator order

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ECS-16 | done |

**Goal.** A world snapshot is a complete in-session state: components holding `Entity` round-trip
through it, and after any restore the world hands out exactly the ids the live world would.

**Read first.** `reviews/ecs21-expansion-review.md`; `reviews/ecs16-expansion-review.md`
(facts 1 to 3); module spec What to build items 15 and 20 and Entity lifecycle; `src/lib.rs`
(`Entity`, `spawn_now`, `flush_reserved`, `EntityReserver`, `despawn`, `remove_from_storage`,
`restore_entity_state`, `snapshot_ron`, `restore_ron`, `restore_ron_known`, `restore_binary`,
`snapshot_entities`, `restore_entities`); `src/guid.rs` (`EntityGuid`'s `Reflect`);
`euc_verify/src/determinism.rs` (`SimState`); `euc_script/src/plugin.rs` (`swap_to`).

**Change.** `euc_ecs/src/lib.rs`, `euc_ecs/src/tests.rs`, `euc_verify/src/determinism.rs`,
`euc_script/src/tests.rs` (one test); docs below.

**API.**

```rust
// Entity: Serialize/Deserialize as its canonical agent id, "<index>v<generation>" ("3v1").
impl serde::Serialize for Entity { /* … */ }
impl<'de> serde::Deserialize<'de> for Entity { /* canonical text only; generation 0 refused */ }
// Entity: Reflect as Value::Str(agent_id()), TypeInfo::leaf("Entity", TypeKind::Primitive).
impl euc_reflect::Reflect for Entity { /* … */ }
```

**Steps.**
1. `Entity` serde and `Reflect` as above. A decoder accepts a string only when
   `Entity::from_agent_id(s)` exists and its `agent_id()` equals `s` (so `"+3v1"`, `"03v1"` and
   generation 0 are refused); serde errors and `ReflectError::Type` name `"Entity"` and the form
   `"<index>v<generation>"`. A dead entity's id stays legal data (a stale handle).
2. `WorldSnap` and `EntitySnap` gain `free: Option<Vec<u32>>` with
   `#[serde(default, skip_serializing_if = "Option::is_none")]`. Snapshots write
   `Some(free)` only when the free list is not the dead indices in ascending order.
3. Every restore path decodes and checks `free` before anything changes: a permutation of the
   snapshot's dead indices (length equal to the dead count, each below `generations.len()`, each
   dead, no repeats), else `EcsError::Snapshot`. `restore_entity_state` takes it when present and
   derives ascending when absent. MSNP stays version 1; `schema_hash` is unchanged.
4. Every restore path refuses, before any change, a target world with pending reservations
   (`EcsError::Snapshot("reservations pending: flush or drop them before restoring")`). The
   `snapshot_ron` and `snapshot_entities` docs say a snapshot is the world as of the last flush:
   unflushed reservations, deferred operations and queued events are not in it.
5. `euc_verify`'s `SimState` reads the optional `free` and folds it into the `(entities)`
   pseudo-component's hash and diff; absent, the hash is as before.
6. Docs: ECS spec Implementation status; Entity lifecycle gains the rules (world snapshots keep
   ids exactly and never remap; persistent formats map `Entity` to `EntityGuid` at their own
   boundary and each decides in its own WP what a reference to an entity without a guid does;
   replication maps to `NetEntity`; container `TypeInfo` does not expose its element type yet);
   Snapshots item notes the free list and that the built-in `ChildOf` column keeps its hex-bits
   rows; reflection spec Still to do gains the container element-type line; `progress.md`.

**Tests.**
- `entity_serde_is_the_agent_id`: RON and `serde_json` give `"3v1"`; non-canonical strings,
  generation 0 and numbers are refused.
- `entity_reflects_as_agent_id`: `Value::Str("3v1")`, `TypeInfo` name `"Entity"`; the same
  refusals as serde.
- `entity_refs_survive_ron_and_msnp`: a `register_reflect` component with `Option<Entity>` and
  `Vec<Entity>` and a `register_reflected` component with `Entity`, including a stale handle and
  `None`; equal after RON and MSNP round trips, identical bytes on a second snapshot.
- `agent_json_matches_for_serde_and_reflect`: the same `Entity` shows as `"3v1"` through
  `ComponentType::of` and `ComponentType::reflect`.
- `spawns_after_restore_match_live_world`: despawns out of index order interleaved with spawns;
  the next eight `spawn`s and `reserve_entity` ids are equal in the live world and after
  `restore_ron`, `restore_binary` and `restore_entities`.
- `ascending_or_no_despawns_writes_no_free_list`: no `free` field; `WITHOUT_HIERARCHY_MSNP`
  unchanged.
- `restore_refuses_a_bad_free_list`: a repeat, an alive index, a missing dead index and one past
  the end, each leaving the world unchanged.
- `snapshot_is_as_of_the_last_flush`: a snapshot taken with a reservation pending restores into a
  fresh world that hands out the reserved id again; `restore_refuses_pending_reservations`: a
  target with a pending reservation is refused and unchanged.
- `euc_verify`: `free_list_order_changes_the_entities_hash`; a snapshot without `free` hashes as
  before.
- `euc_script`: `swap_keeps_entity_refs`: a plugin component with `Option<Entity>` survives
  `swap_to`, and spawns after the swap match the live world.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs -p euc_verify -p euc_script`; `cargo run -p xtask -- ci`; the
docs in step 6 are updated.

**Review.** One text form for `Entity` everywhere (serde, `Reflect`, JSON), canonical only. Worlds
that never needed the free list keep their bytes. A bad free list or pending reservations change
nothing. The determinism checker sees allocator order. No new `unsafe`, settings or crates.

**Built (2026-11-06).** `Entity` has hand-written serde and `Reflect` impls in `src/lib.rs` over a
private `from_canonical_agent_id`; `WorldSnap` and `EntitySnap` carry `free`, written by
`free_for_snapshot` (an ascending list is the derived one, since the free list is always a
permutation of the dead indices) and checked by `check_free_list`. `restore_entity_state` is every
restore's first change, so it refuses pending reservations and a bad free list before touching
anything. `map_reflected_snapshot` reads and writes the same `WorldSnap`, so a plugin swap keeps
the field. The tests are in `tests/entity_refs.rs` (`agent_json_matches_for_serde_and_reflect`
needs the `tools` feature, so a bare `cargo test -p euc_ecs` skips it; the workspace test runs it through `euc_engine_mcp`'s feature unification), `euc_verify`'s `determinism.rs` and `euc_script`'s `tests.rs`.
`WITHOUT_HIERARCHY_MSNP` is unchanged.

**Still open.** Generations wrap after 2^32 reuses of one slot: filed as ECS-27 (`reviews/done-sweep/batch11-ruling-a.md` A4).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-a.md` A4, with ECS-27 filed for generation wraparound; record `reviews/done-sweep/ECS-21.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ECS-22 One canonical name per reflected component

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | ECS-11 | done |

**Goal.** A reflected type has exactly one stable name, its path, so the world, snapshots,
reflection lookups, UI bindings, the agent tools and replication agree whatever the init order. A
short name still works where it is unambiguous, and an ambiguous one is refused, naming the
candidates, everywhere and never silently.

**Read first.** `reviews/ecs22-expansion-review.md`; `reviews/ecs22-expansion.md`;
`reviews/ecs11-pr319-review.md` (Recheck at 41edb1c); reflection spec (`TypeInfo`, derive
attributes, item 3); module spec What to build item 2 and Entity lifecycle rule 5; replication
spec What to build item 1; `euc_reflect/src/registry.rs`; `euc_reflect_macros/src/lib.rs`
(`expand`, `type_attrs`); `euc_ecs/src/lib.rs` (`register_component`, `register_reflect`,
`reflected_reg`, the value and resource lookups, `restore_ron`, `restore_ron_known`, `push_named`);
`euc_ecs/src/agent_surface.rs`; `euc_replication/src/registry.rs` (`register`, `finish`, `bind`);
`euc_replication_macros/src/lib.rs`; `euc_ui/src/template.rs` (`BoundPath`, `check_binding`,
`extract`); `euc_engine_mcp/src/sessions.rs` (`Condition`); `euc_script/src/migrate.rs`.

**Change.** `euc_reflect` (`registry.rs`, `lib.rs`), `euc_reflect_macros`, `euc_ecs` (`lib.rs`,
`agent_surface.rs`, tests), `euc_replication` (`registry.rs`, `lib.rs`, tests),
`euc_replication_macros`, `euc_transport/tests/net_codec_derive.rs`, `euc_ui` (`template.rs`),
`euc_engine_mcp` (`sessions.rs`), `euc_script` (`migrate.rs`, `tests.rs`); docs below.

**API.**

```rust
// euc_reflect
#[non_exhaustive]
pub struct TypeInfo { pub name, pub path: &'static str, pub kind, pub fields, pub variants, pub attrs }
impl TypeInfo {
    pub const fn leaf(name: &'static str, kind: TypeKind) -> Self; // path = name
    pub const fn with_path(self, path: &'static str) -> Self;
    pub const fn with_fields(self, fields: &'static [FieldInfo]) -> Self;
    pub const fn with_variants(self, variants: &'static [VariantInfo]) -> Self;
    pub const fn with_attrs(self, attrs: &'static [Attr]) -> Self;
    pub fn short_name(&self) -> &'static str; // the path's last segment
}
#[non_exhaustive] pub struct FieldInfo { /* fields as now */ }
impl FieldInfo {
    pub const fn new(name: &'static str, type_name: &'static str) -> Self;
    pub const fn with_attrs(self, attrs: &'static [Attr]) -> Self;
    pub const fn with_hints(self, hints: &'static [EditorHint]) -> Self;
    pub const fn with_optional(self, optional: bool) -> Self;
    pub const fn with_doc(self, doc: &'static str) -> Self;
}
#[non_exhaustive] pub struct VariantInfo { /* fields as now */ }
impl VariantInfo { pub const fn new(name: &'static str, fields: &'static [FieldInfo]) -> Self; }
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NameError { Unknown(String), Ambiguous { name: String, candidates: Vec<String> } }
pub fn resolve_name<'a>(name: &str, paths: impl IntoIterator<Item = &'a str>)
    -> Result<&'a str, NameError>;
impl TypeRegistry { /* keyed by path */ pub fn resolve(&self, name: &str)
    -> Result<&'static TypeInfo, NameError>; }
#[doc(hidden)] pub mod __derive { pub trait TypePath { const PATH: &'static str; } }

// euc_ecs::World
pub fn get_value(&self, entity: Entity, component: &str) -> Result<Option<Value>, EcsError>;
pub fn value_changed(&self, entity: Entity, component: &str, since: u64) -> Result<bool, EcsError>;
pub fn reflected_info(&self, name: &str) -> Result<&'static TypeInfo, EcsError>;
pub fn reflected_path(&self, name: &str) -> Result<&'static str, EcsError>;
pub fn resource_value(&self, name: &str) -> Result<Option<Value>, EcsError>;
pub fn reflected_resource_info(&self, name: &str) -> Result<&'static TypeInfo, EcsError>;
pub fn reflected_resource_path(&self, name: &str) -> Result<&'static str, EcsError>;
// EcsError gains:
AmbiguousName { name: String, candidates: Vec<String> }, // "`{name}` names more than one reflected type: …"
UnknownResource(String),
```

**Steps.**
1. `euc_reflect`: the constructors and `#[non_exhaustive]` above; `Attr` stays exhaustive.
   `TypeRegistry` keys by `path` (`get` is an exact path, `resolve` follows `resolve_name`).
   `resolve_name`: an exact path first; otherwise the paths whose last segment equals `name`: one is
   the answer, more is `Ambiguous` with the candidates sorted, none is `Unknown`.
2. The derive builds `TypeInfo` with the constructors. `path` is `#[reflect(path = "...")]` when
   given, else `concat!(module_path!(), "::", <unraw ident>)`; it emits `__derive::TypePath` with the
   same tokens. A pin is type-level only, at most once, two or more `::`-separated ASCII identifier
   segments without `r#`, the last equal to the unraw ident; anything else is a compile error that
   says which rule failed. `TypeInfo::name` is unchanged.
3. `derive(Replicated)`: `NAME = <Self as TypePath>::PATH`. `register` refuses
   `NAME != TypeInfo::path` (`BadName`, message and doc updated).
4. The world: `register_reflect` registers the component, codec and `ReflectReg` under `info.path`;
   after a `bind` it finds the same name and adds only the codec and reflected entry.
   `register_reflect_resource` uses the path too. The reserved-name check reads the short name. Every
   name lookup goes through `resolve_name` and maps `NameError` to `UnknownComponent`,
   `UnknownResource` or `AmbiguousName`. Errors and snapshot messages name the path.
   `register_reflected`, `register_component` and `component_id` keep exact explicit names.
5. Restores: `restore_ron` (and so `restore_binary`) checks every column name against the codecs
   before any change; an unknown one is `EcsError::Snapshot`, and when registered paths end in that
   name the message names them ("unknown column `Health`: reflected columns are keyed by type path
   (ECS-22); this world has `game::Health`"). No fallback. `restore_ron_known` is unchanged.
6. Tools: `ComponentType::reflect` takes the path as `name` and calls the world by path. A surface
   accepts every `ComponentType::name` and, as an alias, each reflected type's short name when no
   other entry has that name or short name; the `ecs_set` `component` enum, `ecs_query` `with`
   items and `ecs_spawn` `components` properties list names then aliases (aliases with the same
   schema); ambiguous short names are left out. Handlers resolve aliases; results key by `name`. No
   tool version changes. `session_run_until` resolves its component at parse (`ComponentType` names
   and aliases, else `reflected_path`) and refuses unknown or ambiguous names.
7. UI: `BoundPath::parse` accepts `::`-separated type segments (a segment may start `r#`).
   `check_binding` resolves with `reflected_path` or `reflected_resource_path` and the row keeps the
   path; `extract` looks up by it.
8. Scripting: `TypeMigration::type_name` and `MigrationMissing` name the path; the `score_v1..3`
   fixtures pin `#[reflect(path = "euc_script::tests::Score")]`.
9. Re-pin `BEFORE_ECS09` exactly as the review's Golden sign-off says; nothing else.
10. Docs: ECS spec Implementation status, What to build item 2 and the ECS-11 rules (remove the
    "Until ECS-22, register reflection first" lines from ECS-11's Still open and `bind`'s doc; fix
    `finish`'s doc); reflection spec (`path`, the pin grammar, what moves a default path and what
    does not, the engine rule that a type pins `euc_<crate>::<Type>` in the WP that first makes it a
    reflected component, a replicated type or persisted, and the sketch's `type_name` is `path`);
    replication spec What to build item 1 (`NAME` is the path; pinning changes the schema hash);
    a "Type paths" section in `docs/games.md`; `progress.md` ECS and reflection rows.

**Tests.**
- `derive_emits_path`: default nested, crate root, pinned, `r#loop` (path ends `::loop`, name
  `r#loop`), a raw module segment, and a type declared in a function body (its module's path).
- Compile-fail doctests: a one-segment pin, a last segment that is not the ident, an empty segment,
  a non-identifier segment, `path` twice, `path` on a field.
- `register_reflect_then_bind`, `bind_then_register_reflect` (in `euc_replication`): one id, one
  name, either order.
- `two_modules_health_in_one_world`: both reflected and replicated; distinct ids and paths.
- `name_mismatch_refused`: a hand-written `Replicated` whose `NAME` is not the path is `BadName`.
- `short_name_lookup_unique_and_ambiguous`: each of the five lookups and `set_value` by a unique
  short name; the ambiguous case is `AmbiguousName` with both paths sorted; an unknown name is
  `UnknownComponent` or `UnknownResource`; an exact path wins over another type's short name.
- `two_modules_settings_resources`: both reflected resources are readable by path.
- `type_registry_keys_by_path`: two `Health`s both kept; `get` by path; `resolve` unique and
  ambiguous.
- `restore_refuses_short_keyed_columns`: an old short-keyed snapshot is refused, the message names
  the path, and the world is unchanged (entities, guids, columns).
- `pinned_path_survives_module_move`: a hot swap from `mod a` to `mod b` with a pin restores the
  column; without one it is in `types_dropped`.
- Tools: `ecs_spawn`, `ecs_set` and `ecs_query` with a reflected type by path and by unique alias,
  results keyed by path; with two `Health`s the short name is refused and the error lists both
  paths; `session_run_until` refuses an unknown and an ambiguous component.
- UI: a binding by path; an ambiguous short name refused at bind naming both paths; existing
  short-name template tests pass unchanged.
- Unchanged bytes: `repl_schema.json`, `catalogue.json` (`euc_engine_mcp_client`'s catalogue test)
  and `WITHOUT_HIERARCHY_MSNP`.

**Settings.** None.

**Done when.** `cargo test -p euc_reflect -p euc_reflect_macros -p euc_ecs -p euc_replication
-p euc_transport -p euc_ui -p euc_script -p euc_engine_mcp -p euc_engine_mcp_client`;
`cargo run -p xtask -- ci`; the docs in step 10 are updated; the only changed golden is
`BEFORE_ECS09`, as approved.

**Review.** One path per type from one constant, used by the world, snapshots, replication and
tools; init order cannot change a name. No lookup answers "absent" for an ambiguous name. Unpinned
replication is byte-identical on the wire and in its golden. A short-keyed snapshot is refused
before anything changes, naming the path. `TypeInfo`, `FieldInfo` and `VariantInfo` can grow
without breaking downstream. The Built note lists the downstream changes for the studio and games
(constructors, `Result` lookups, `TypeRegistry` keys, tool output names). No new crates, `unsafe`
or settings.

**Built (2026-11-06).** `euc_reflect`'s `TypeInfo`, `FieldInfo` and `VariantInfo` are
`#[non_exhaustive]` with `const fn` constructors and `with_*` builders, and `TypeInfo::path` is
new. `derive(Reflect)` builds them through those, checks a `#[reflect(path = "...")]` pin at
expansion (each rule has its own message, unit-tested in `euc_reflect_macros` and doctested as
`compile_fail` in `euc_reflect`), and emits `__derive::TypePath` from the same path tokens.
`derive(Replicated)` sets `NAME = <Self as TypePath>::PATH`, and `register` refuses `NAME !=
TypeInfo::path`. `resolve_name` is the one name rule; `TypeRegistry`, the world, the `ecs_*`
tools (through `ComponentType::find`), `session_run_until` and UI bindings use it. In the world,
`reflected_reg` and `resource_reg` resolve through it and map `NameError` to `UnknownComponent`,
`UnknownResource` or `AmbiguousName`. `restore_ron` checks every column against the codecs before
`restore_entity_state` (`check_column_known`), so a short-keyed snapshot changes nothing. UI rows
keep the parsed name and resolve it on an extract, caching the path, because `instantiate` has no
world. `UiBindings` remembers the world's id and `World::reflected_epoch` (which rises with each
new reflected registration) the paths were resolved at; a change clears every cached path, so a
short name that turns ambiguous stops reading the first type. A row whose name does not resolve
reads nothing and counts in `ExtractStats::unresolved`; `UiTemplate::check` names why. A game's UI
loader calls `UiTemplate::check(&world)` once the world has its registrations, in development
builds and in tests. The tools resolve through `ComponentType::find`, which uses `resolve_name`
over the reflected entries' paths and returns `NameError`; the schema lists an alias exactly when
`find` resolves it to its own entry. Tests:
`euc_reflect/tests/type_path.rs` (`derive_emits_path`) and `registry.rs`
(`type_registry_keys_by_path`, `resolve_name_prefers_an_exact_path`); `euc_ecs/tests/type_paths.rs`
(`short_name_lookup_unique_and_ambiguous`, `an_exact_path_wins_over_another_types_short_name`,
`two_modules_settings_resources`, `restore_refuses_short_keyed_columns`); `euc_ecs`'s
`agent_surface` tests; `euc_replication/tests/registry.rs` (`register_reflect_then_bind`,
`bind_then_register_reflect`, `two_modules_health_in_one_world`) and `src/registry/tests.rs`
(`name_mismatch_refused`); `euc_ui/tests/template.rs` (`bindings_name_types_by_path`,
`cached_paths_follow_new_registrations`);
`euc_engine_mcp`'s `run_until_refuses_unknown_and_ambiguous_components`; `euc_script`'s
`pinned_path_survives_module_move`. The only golden that changed is `BEFORE_ECS09`, as approved;
`repl_schema.json`, `catalogue.json` and `WITHOUT_HIERARCHY_MSNP` are byte-identical.

Downstream changes for the studio and games:
- A `TypeInfo`, `FieldInfo` or `VariantInfo` struct literal becomes `TypeInfo::leaf(..)` with
  `with_*`, `FieldInfo::new(..)` or `VariantInfo::new(..)`; `..info` becomes `with_fields` and the
  like.
- `get_value`, `value_changed`, `reflected_info`, `resource_value` and `reflected_resource_info`
  return `Result`; `Ok(None)` or `Ok(false)` is the old `None` or `false` for a known name.
- `TypeRegistry::get` takes the exact path; `resolve` takes a path or a unique short name.
  `reflected_names` and `snapshot_names` list paths.
- `ecs_*` results and `ComponentType::reflect`'s `name` are paths; short names still work as input
  while unique.
- A hand-written `Replicated` sets `NAME` to its `TypeInfo::path`.
- `TypeMigration::type_name` and `MigrationMissing` name the path.
- A world snapshot saved before this change is refused by `restore_ron`; rekey its reflected
  columns by path with a text edit.
- `ExtractStats` has a new `unresolved` field.

**Still open.** Filed as ECS-31 (delegated review, Decision Maker, 2026-11-22). A snapshot row that fails to decode after the name check stops a restore
part-way, with the entity state already restored (predates ECS-22); it needs a decode pass before
any change in its own WP.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A7, with ECS-31 filed; record `reviews/done-sweep/ECS-22.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### ECS-23 Whole-world rollback for `RollbackSession`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ECS-10, ECS-21 | done |

**Scope.** NETC-09's full-world snapshot every frame, and its restore over at most 8 frames. It is
for a world that holds only the deterministic simulation: no replication sink, and no netcode map
into it.
- **What it restores.** It extends ECS-10's typed copies to the whole world, and restores:
  - the allocator: generations, alive bits and the free list, so ids are re-issued exactly, as
    ECS-21's restores do;
  - every simulation component. Non-`Copy` ones are copied with `Clone`, through `clone_from`
    into reused buffers;
  - the built-in `EntityGuid` and `ChildOf` state, with the guid index and `Children` rebuilt
    through the hooks' `reset`.
- **What must hold.** The ECS-10 Resolutions of 2026-10-29 and 2026-11-06 apply: the guid index
  equals a scan, `Children` equals a rebuild, and later spawns give the captured world's ids. The
  removal log is handled as a whole-world restore handles it.
- **Decide and document:**
  - Module rule 3 holds within one timeline: an id from a rolled-back future can be issued again.
    That is already true of every whole-world restore since ECS-21.
  - A `World` timeline counter, bumped by every restore that changes the allocator, so external
    holders (UI, scripts, tools) can drop cached `Entity`s.
  - Whether `GuidMinter::state()` is restored beside the snapshot, under ECS-18's rewind rule.
  - Whether resources are in the snapshot.
  - Canonical row order after a restore, so that peers with different histories iterate in the
    same order (module spec item 16). The alternative is a checksum that ignores row order,
    together with systems that do not depend on it.

  Generation wraparound is ECS-27.
- **Gate:**
  - `bench_rollback_8` (the prediction spec's row);
  - a checksum test of two worlds that took different mispredicted histories;
  - a whole-world budget row.

**Spec.** Prediction spec Rollback mode and item 19; module spec items 15, 16 and 20; ECS-21;
`reviews/ecs10-expansion-review.md`.

**Expanded (2026-12-11).** The outline above, made concrete. The calls it left open were made
here under the delegation to decide for the person; each is a **Decision** below for review.

- **API.** `WorldRollbackSet::builder()` with `with::<T: Component + Clone>()`,
  `resource::<R: Resource + Clone>()` and `event::<E: Event + Clone>()`, then `bind(&World)`
  (refuses an unregistered component, naming it; `EntityGuid`, `ChildOf` and `Children` are
  always in). `World::capture_world`, `capture_world_into` (reuses a `WorldSnapshot`'s buffers),
  `restore_world` (returns `WorldRestore { allocator_changed, archetypes_dropped }`) and
  `timeline`. `WorldSnapshot::new`, `alive_count` and `memory_bytes`.
- **Capture.** Copies the allocator (generations, alive bits, the free list in its order), the
  archetype list with every archetype's signature, entity rows, column values and added ticks,
  every non-empty sparse set in dense order, the archetype edges, the guid index, and the
  listed resources (or their absence) and both queues of the listed events. Values go through
  `clone_from` into the kept buffers. It refuses a set bound to another world, and a world one of
  whose live entities holds a component type the set does not list (naming it), and then leaves
  the snapshot as it was.
- **Restore.** Checks first: filled from this world, no reservations pending, no deferred
  operations pending, and, when the table list no longer starts with the captured one (after a
  RON restore), an empty column for every captured type. Nothing after the checks can fail.
  Then it puts back the allocator; drops archetypes created after the capture (or rebuilds the
  list in the captured order); puts every row back in its row and every sparse set in its dense
  order; rebuilds `location`; puts back the listed resources and events; and, when the guid
  index differs, runs every hook's `reset` and rebuilds it from the captured index. No hook
  runs. `Children` comes back as a column with `ChildOf`, so it equals a rebuild.
- **Decision: row order.** A restore gives back the captured layout exactly (archetype order,
  row order, sparse dense order, free list order), rather than a canonical order. A peer that
  rolled back and re-simulated is then the peer that never mispredicted, iteration order and
  later ids included, so a checksum may depend on row order and systems may iterate in order.
  Peers that join from a RON snapshot rebuild in entity index order (ECS-21) and are not covered:
  RollbackSession starts every peer from the same world.
- **Decision: timeline.** `World::timeline()` starts at 0 and is bumped by every restore that
  changes the allocator: `restore_world` when generations, alive bits or the free list differ,
  and every RON or binary restore likewise. Module rule 3 holds within one timeline: an id from a
  rolled-back future can be issued again.
- **Decision: `GuidMinter`.** Not restored. It is not `Clone`, so it cannot be listed. A rollback
  world does not mint: a guid minted in a rolled-back future would be minted again for another
  entity, which ECS-18's rewind rule allows only while nothing minted after the state escaped.
  Rollback worlds use derived guids or none; a game that must mint there keeps a
  `GuidMinterState` beside its ring and restores it under that rule itself.
- **Decision: resources and events.** In the snapshot only when listed. Unlisted ones are left
  alone, so the session's own state (input queues, handles, the job pool) survives a rollback.
- **Decision: change detection.** Every restored row is a change at the current change tick and
  keeps its captured added tick; the change tick is not rolled back; the removal log is cleared,
  as every whole-world restore clears it (`removals_since` from before it is `RemovalsLost`).
- **Allocation.** A steady-state `capture_world_into` allocates nothing, and nor does a restore
  once the world's buffers have grown, except for heap values a window removed (cloned back).
  `derive(Clone)` does not forward `clone_from`, so a type with heap data implements it by hand
  to keep its buffers; `Children` now does.
- **Benches.** The prediction spec's `bench_rollback_8` belongs to `euc_netcode` and NETC-09,
  which builds `RollbackSession`. Its ECS share is `bench_world_rollback_8` (one restore, then
  eight `Tick` runs with a capture before each), on a P1-scale fixture this WP defines: 2,000
  characters with six components, 1 in 20 a parent of two, 1 in 10 with a guid. Rows:
  `bench_world_rollback_8` ≤ 1 ms, hard 2 ms (half the prediction row, leaving the rest to the
  session and real systems), and `bench_world_capture_p1` ≤ 0.05 ms, hard 0.1 ms.
- **Not in scope.** Public hooks (ECS-17) are not run by a whole-world restore; if ECS-17 lands
  first, its `hooks_muted` rule applies here unchanged. Generation wraparound is ECS-27.

**Built (2026-12-11).** `src/world_rollback.rs` holds the set, its builder, `WorldSnapshot` and
`WorldRestore`, and `World::capture_world`, `capture_world_into`, `restore_world` and
`timeline`. `src/storage.rs` gains `TypedCol::clone_into_vec` and `assign_from` (clone through
`clone_from`, chunk by chunk), `Column::truncate_erased`, `Archetype::rows_mut`, and
`SparseSet::assign` and `empty_in_place`. `World` gains a `timeline` counter, bumped by
`restore_entity_state` too. `Children` implements `Clone` by hand.
- On this container, release, 40 samples: `bench_world_rollback_8` 0.31 ms median,
  `bench_world_capture_p1` 0.008 ms median.
- Tests: `tests/world_rollback.rs`:
  `two_peers_with_different_mispredicted_histories_checksum_the_same` (the gate: a peer that
  learns inputs five frames late, predicts the last confirmed input and rolls back up to eight
  frames, against one that never mispredicts, over 240 frames with more than 20 rollbacks and
  archetypes made only in mispredicted futures; the blake3 of the RON snapshot, both iteration
  orders, the score resource and the archetype count match, and the same run without rollback
  does not), `rollback_respawns_same_ids`, `whole_world_rollback_keeps_hierarchy`,
  `whole_world_rollback_keeps_guid_index`, `restore_gives_back_the_captured_world`,
  `capture_refuses_a_component_the_set_does_not_list`, `bind_refuses_an_unregistered_type`,
  `restore_refuses_and_changes_nothing`, `resources_and_events_the_set_lists_come_back`,
  `timeline_moves_when_the_allocator_changes`, `restore_after_a_ron_restore_rebuilds_the_tables`,
  `restored_rows_are_changes_and_keep_their_added_ticks`, `queries_see_the_restored_tables`;
  `tests/world_rollback_alloc.rs` (`harness = false`, counting allocator: a ring of four
  captures and restores allocate nothing over 16 frames of value edits, heap edits, sparse
  toggles, a despawn and a spawn, and a new archetype); the P1 fixture in
  `fixtures_run_in_smoke_mode`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 4: MARK; built in #996 (`d6eb9e0bb`); its five Decisions accepted, the `bench_world_rollback_8` and `bench_world_capture_p1` rows and their `verify/baselines` entries approved, and its code-pin rows accepted (delegated) in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### ECS-24 Cosmetic components: in snapshots, out of state hashes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-21 | done |

**Scope.** Outline. A registration flag (for example `register_reflected_cosmetic`) for a
component that is presentation state: it stays in `snapshot_ron`, so script hot reload and agent
sessions restore it and agents can inspect it, and it is left out of a state-hash view of the
world, so a hash cannot see frame times. One hash definition, used by `euc_verify`'s determinism
checker and by agent sessions. First users: `euc_gameplay`'s `CameraRig` lag state and
`CameraView` (GAME-29 settled the GAME-24 review's N5 by keeping determinism runs on tick
presentation until this exists). Tests: a cosmetic component round-trips through a snapshot; two
worlds that differ only in cosmetic components hash the same; a non-cosmetic difference still
diverges.

**Spec.** This module's spec (reflection and snapshots); verification "Determinism".

**Built.** `euc_ecs`: `World::register_reflected_cosmetic` and `register_reflect_cosmetic` (a `cosmetic` flag on the snapshot codec), `is_cosmetic`, `cosmetic_names`, `state_view_ron` (the snapshot without cosmetic columns) and `state_hash` (FNV-1a 64 over the view). The one hash definition: engine-mcp's `sessions::state_hash` (every session hash, call log and replay check), `euc_verify_harness::state_hash` and `euc_verify`'s `EcsRun::state` (the determinism checker) all read the view. With no cosmetic component the view is the snapshot's text and the hash is the one sessions gave before, so stored hashes and call logs stay valid. `euc_gameplay` registers `CameraRig` and `CameraView` cosmetic. Tests: `euc_ecs/tests/cosmetic.rs` (round trip through a snapshot; worlds that differ only in cosmetic components hash the same, with the components or without them; a non-cosmetic difference diverges; no cosmetic component, view = snapshot and the old FNV); `euc_gameplay/tests/present.rs` `presentation_never_feeds_back_into_simulation` now also asserts the `Frame` world's snapshot differs from the `Tick` world's and their state hashes match; `euc_verify` `an_ecs_run_leaves_cosmetic_components_out`.

Not changed here: GAME-29's determinism runs stay on `Tick` presentation (moving them to `Frame` is the gameplay owner's step now that the hash allows it), and the binary `MSNP` snapshot keeps every column.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 5: MARK; built in #992 (`cbff1f764`); the ECS human review of the one state hash given in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### ECS-25 Allocation-free sparse writes in typed queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ECS-02 | done |

**Goal.** The sparse `&mut T` fetch takes rows from the dense column without collecting a `Vec` per
iteration. Today `MutFetch::offer` (`euc_ecs/src/query.rs`:592 to :600) collects a
`Vec<Option<&mut T>>` of the whole dense column on every `iter_mut`, `get_mut` and
`for_each_chunk`, so `get_mut` on a sparse `&mut T` is also O(column), against ECS-02's "No
allocation per `iter` call after the first". Off the P3b → P4 gate. Filed by the ECS-02 done ruling
(`reviews/done-sweep/batch4-ruling-a.md` A1).

**Tests.** A `harness = false` counting-allocator test (as `tests/changed_alloc.rs`) shows that
`iter`, `iter_mut` and `get_mut`, over table and sparse components, reading and writing, allocate
nothing after warm-up.

Amended by the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`): the test covers `for_each_chunk`, and reads as well as writes.

**Built.** The sparse `&mut T` fetch (`SparseItems`, `src/query.rs`) splits the first row it is asked for straight off the dense column (chunk `slot / cap`, row `slot % cap`), so `get_mut` is O(1) and allocates nothing; a second row turns the rest into one slot list whose buffer comes from a per-thread pool of emptied buffers (at most 8 per thread, moved between element types by an in-place `collect` of an empty `Vec`, with no `unsafe`), so iteration allocates nothing once a thread has iterated a column that long. Tests: `tests/query_alloc.rs` (`harness = false`, counting allocator: `iter`, `iter_mut`, `get_mut` and `for_each_chunk` over table and sparse components, reading and writing, allocate and free nothing after five warm-up rounds; it fails on the old fetch at `iter_mut, sparse write`), `tests/query.rs` `sparse_writes_reach_the_right_rows_across_chunks`.

**Spec.** [ecs.md](../../modules/core/ecs.md) (queries).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row ECS-25; record `reviews/done-sweep/ECS-25.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ECS-26 Parallel-wave sync order test

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ECS-04, ECS-32 | done |

**Goal.** Off the P3b → P4 gate. Filed by the ECS-04 done ruling (`reviews/done-sweep/batch10-ruling-a.md` A2). The determinism test
has one command-buffering system, and the first wave has none, so nothing checks the property that
makes the modes agree: two systems in one parallel wave whose commands apply in schedule order, not
in finish order.
- After a system panics, `run_wave` and `invoke` leave the placeholder `Body::Legacy(|_| {})` in
  the system table, so a world whose schedule panicked silently runs no-ops if a caller catches the
  panic and goes on. Either restore the bodies on unwind, or document that such a world must be
  dropped.
- Amended by the ECS-06 done ruling (`reviews/done-sweep/batch11-ruling-a.md` A3), size XS to S: `Commands::spawn` reserves when the
  system runs (ECS-06), so in `ExecutorMode::Parallel` two systems of one wave that spawn take ids
  in finish order. Either hand a wave's reservations out in schedule order, or document in the
  module spec's parallel-execution section that Parallel mode does not give the ids Deterministic
  mode gives.

**Tests.** Two or more function systems in one wave each push commands that write the same resource
or spawn entities. A job system whose finish order differs from schedule order (Shuffle, or a
barrier that releases the later system first) must give the deterministic mode's snapshot and
change ticks. Reverting the sort in `execute` must fail it. The spawn case asserts whichever rule
the amendment above chooses; the resource-writing case stays as filed.
- Amended by the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`, option (a)): spawns move to a `SpawnCommands` parameter that declares a write to a private allocator marker, so the ids are the same in every mode; ECS-32 lands first in the same PR.

**Built.** `SpawnCommands` (`src/system.rs`) holds `spawn` and `spawn_with` and declares `write_resource::<EntityAllocator>()`, a crate-private marker; `Commands` keeps `insert`, `remove`, `despawn` and `push` and declares nothing (a `compile_fail` doctest shows `Commands::spawn` is gone). `execute`, `run_wave`, `apply_sync`, `invoke`, `flush_deferred` and the run-condition check restore every taken body on unwind. A panicking run's own buffer is dropped (`SystemParam::discard`; an `add_system*` system's deferred changes are truncated); the systems that finished keep theirs, which are moved out of the system's state (`SystemParam::take_buffered`) and apply in schedule order at the start of the next sync point, ahead of the next run's and safe from a panic in it; a sync item that panics part-way drops the rest of itself, and the items after it stay pending, behind what a panicking flush at that sync point left (PR #706 re-review, R1 and R2). After the PR #706 review (B1), `pack` also keeps every system that takes the whole world after every earlier system. Tests (`tests/spawn_order.rs`, on a Shuffle job system with a probed seed that starts the later job first): T1 spawning systems take ids in schedule order (the snapshot is asserted first); T2 `Commands` alone does not serialize; T3 a later reserver never runs in an earlier wave; T4 a wave's commands apply in schedule order (same wave and across waves); T6 a caught panic leaves no no-op system and pins what applies (the panicking run's command never does; Deterministic 10,101, Parallel 10,202), and a panicking run condition is kept; T7 two `add_system*` spawners with disjoint names keep schedule order and ids. After the re-review: kept commands apply before the next run's (`[a1, l1, a2, l2, c2]`), survive the system panicking again, and a panicking flush keeps what follows in order; all three fail on f925887's code (logged). T5 (`euc_verify/tests/determinism.rs`) runs the two spawners on a Shuffle seed 1 job system, so it can fail; VER-30 is filed for the checker, which gives no ECS world a job system. (Since VER-30, done: the checker gives a Parallel world a pool, and T5 runs on its `EcsJobs::Shuffle { seed: 1 }`.) Mutations (`ci-logs/p4m/ecs26-mutations.log`): no allocator write fails T1 (the ids differ), T3 and T5 (diverged at tick 3); no sort fails T1 and T4; the old `pack` fails T3, T7 and two of `waves.rs`'s three tests; T7 fails against the 2bd1bca `pack`.

**Spec.** [ecs.md](../../modules/core/ecs.md) (parallel execution).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row ECS-26; record `reviews/done-sweep/ECS-26.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ECS-27 Generation wraparound

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ECS-21 | done |

**Goal.** Off the P3b → P4 gate. Filed by the ECS-21 done ruling (`reviews/done-sweep/batch11-ruling-a.md` A4). A slot whose
generation reaches `u32::MAX` is retired, not reused at generation 1 (module rule 3). Slot reuse
is last-in first-out, so one hot spawn and despawn loop drives one slot's generation; at a thousand
reuses a second it wraps in about fifty days of server uptime.
- Retiring a slot breaks ECS-21's "the free list is a permutation of the dead indices"
  (`check_free_list`, `free_for_snapshot`'s ascending test), so the snapshot form and its check
  change with it. `reserve` must skip retired slots, as `spawn_now` does.

**Tests.** A slot driven to the last generation is never handed out again, through `spawn`,
`reserve_entity` and a snapshot round trip.

**Spec.** [ecs.md](../../modules/core/ecs.md) (entity lifecycle).

**Built.** A slot is retired when an entity at generation `u32::MAX` is despawned:
`remove_from_storage` leaves it off the free list, so `spawn`, `reserve_entity` and
`EntityReserver` never see it and it stays dead for good (`is_retired` in `euc_ecs/src/lib.rs`).
The free list is now a permutation of the dead, unretired indices. A snapshot still leaves the
free list out when it is ascending, a restore derives it skipping retired slots (a retired slot is
recognised by its stored generation, so the snapshot form and MSNP's version are unchanged), and
`check_free_list` refuses a free list that names a retired slot or misses an unretired dead one.
`reserve` needed no change of its own: it reads the free list. Tests (`euc_ecs` `src/tests.rs`):
`a_slot_at_the_last_generation_is_retired_through_spawn`, `..._through_reserve` and
`a_retired_slot_stays_retired_through_a_snapshot` (which also checks the restored world hands out
the live one's ids and that a snapshot listing the retired slot as free is refused).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` ECS-27, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/ECS-27.md`.

### ECS-28 `World::remove_value` by component path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-13 and WPART-10 done rulings (`reviews/done-sweep/batch13-ruling-b.md` B4, B5).
Remove a component by its reflected path, as `get_value` and `set_value` read and write by path,
so world partition can record a component the game removed (WPART-13) and a data layer's
override can add a component and take it away again (WPART-10).

**Tests.** A component removed by path and then restored. In the same change, WPART-10's
overrides may add components, and WPART-13 may record removals.

**Spec.** [ecs.md](../../modules/core/ecs.md) (reflection bridge).

**Built.** `World::remove_value(entity, component)` removes a reflected component by its
path or a unique short name, as `get_value` and `set_value` take it, and returns the value it held
(`Ok(None)` when the entity had none, which changes nothing). `ReflectReg` gains a `remove` entry
that calls the typed `World::remove`, so hooks (the guid index), removal records and the
`Children` guard apply as for a typed removal. Names resolve as for `get_value`: unknown or
ambiguous names are errors, and a dead entity is `EcsError::Dead`. Tests: `tests/reflect.rs`
`remove_value_by_path_then_restore` and `remove_value_then_snapshot_round_trip`, and
`tests/guid.rs` `remove_value_by_name_unindexes_the_guid`. WPART-10 and WPART-13 can now use it;
neither was changed here.

Filed WPART-36 (overrides add and remove components; saves record removals). The ruling named WPART-34, which batch 38 had taken, and WPART-35 was taken in batch 41.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` ECS-28, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/ECS-28.md`.

### ECS-29 Run `euc_ecs`'s chunk tests under Miri

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the ECS-05 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B7). `chunk.rs` is the only
`unsafe` under the ECS, and the ci Miri step runs only `euc_memory` and `euc_kernel`. Add `cargo miri
test -p euc_ecs --lib chunk::` to the step, and make a change under `euc_ecs/src/chunk.rs` or
`storage.rs` require it.

**Tests.** The Miri step runs the chunk tests when `chunk.rs` changes.

**Spec.** [ecs.md](../../modules/core/ecs.md) (storage).

**Built.** `cargo run -p xtask -- miri` also runs `cargo miri test -p euc_ecs --lib -- chunk::`, and a change to `euc_ecs/src/chunk.rs` or `storage.rs` makes the step required (MEM-17's `MIRI_PATHS`), so with Miri missing it fails. Test: the same `miri_tests` case covers both paths; the chunk tests pass under the pinned Miri in this container.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row ECS-29; record `reviews/done-sweep/ECS-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ECS-30 ECS hard-limit misses: fix or restate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-08 | done |

**Goal.** Off the P3b → P4 gate unless a person puts it on. Filed by the ECS-08 done ruling (`reviews/done-sweep/batch16-ruling-a.md`
A3). The logged release medians (`ci-logs/done-sweep/extra-b16.log`:10 to :41) are past their hard limits by far: iteration
6.59 ms against 0.6, parallel 2.88 ms against 0.12, spawn of 100k 522 ms against 6, despawn 12.9 ms
against 4, snapshot 175 ms against 8. Today only a "P1 debt" line in `progress.md` names them. Spawn
at about 5 µs an entity is the engine's own cost, not the machine's; 1M × 64 B in 0.6 ms may not be
reachable on any CPU, which is a budget question for a person. Profile each row, then fix it or
bring the row to a person with the numbers.

**Tests.** Each row's bench, logged in release, within its hard limit or with its new limit
approved.

**Built.** Three fixes from profiling (callgrind on the row loops), with no change to any API or
behaviour:
- **A spare chunk.** A column keeps at most one empty chunk after its last row
  (`TypedCol::push` and `pop`). Before, an entity built by inserting one component at a time
  passed through archetypes that it left empty, and each pass allocated and zeroed a 16 KiB
  block and then freed it: about 70 % of `bench_spawn_batch`'s instructions.
- **A despawn boxes nothing.** `Archetype::drop_row` drops a despawned row's values in their
  columns (`Column::swap_remove_drop`) instead of boxing each one to throw it away, and
  `remove_from_storage` no longer clones the sparse type list for every despawn.
- **The row path inlines.** Each `fetch`, `has` and `keep`, `QueryIter::row`, `next_before`
  and `next`, and `RowsMut::take` are `#[inline]`, and `TypedCol::get` divides by its chunk
  capacity as a constant for `T` (`chunk_capacity` is a `const fn`). An insert's `Vec<Part>`
  has room for the part it adds.

**Measured** (release medians of 15, `cargo test --release -p euc_ecs --test bench -- --ignored
--test-threads=1`, this 4-core cloud container, before on `main` and after on this branch):

| Row | Hard limit | Before | After |
|---|---|---|---|
| `bench_iter_simple` | 0.6 ms | 11.6 ms | 9.0 ms |
| `bench_par_iter_simple` | 0.12 ms | 3.6 ms | 2.8 ms |
| `bench_spawn_batch` | 6 ms | 663 ms | 126 ms |
| `bench_despawn_batch` | 4 ms | 18.1 ms | 10.3 ms |
| `bench_despawn_tracked` | 4 ms | 23.3 ms | 13.6 ms |
| `bench_snapshot` | 8 ms | 213 ms | 210 ms |

The other rows are unchanged (within noise), and these rows were already in their limits:
`bench_rollback_restore` 0.050 ms, `bench_rollback_capture_10k_x8` 0.28 ms,
`bench_rollback_restore_10k_x8` 0.61 ms, `bench_world_rollback_8` 0.35 ms,
`bench_world_capture_p1` 0.013 ms, `bench_schedule_500_systems` 302 ns, `bench_sparse_toggle`
17 ns. Two other rows are past their limits too: `bench_archetype_move` at 192 ns (limit 120) and
`bench_random_get` at 43 ns (limit 50, inside).

**For a person.** These rows still miss, and each needs a decision:
1. **Iteration is past what this machine can do.** A plain `Vec` loop doing the same work
   (1M rows, read 32 B, write 32 B) takes 1.39 ms here, so the 0.6 ms limit is below this
   machine's floor. The 14-worker parallel row cannot be run on 4 cores. The ECS loop is still
   about 6.5 times the plain loop: about 80 instructions a row against 6. Closing that needs
   chunk-wise iteration, filed as ECS-42. The question for a person is whether the limits
   should be stated against a plain-loop floor measured on the runner, or kept as absolute
   numbers for the console-baseline machine.
2. **The binary snapshot is RON text in a header.** `snapshot_binary` wraps `snapshot_ron`,
   so the 8 ms row measures text encoding. Meeting it needs the column-blob format that the
   spec's Data formats section describes, filed as ECS-40.
3. **A spawn moves every component once per insert.** `bench_spawn_batch` inserts five
   components one at a time, so each entity makes five archetype moves that box and unbox its
   values. Meeting 6 ms needs a bundle insert that places an entity in its final archetype in
   one move, filed as ECS-41.

**Tests.** `cargo test -p euc_ecs` passes unchanged, including the chunk-address and memory
tests.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Performance budgets).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 6: built in #1093. Its three fixes measured; ruling: the hard limits stay absolute for the reference machine, no row restated. Snapshot, spawn and iteration are ECS-40, ECS-41 and ECS-42; the despawn rows and `bench_archetype_move` are ECS-45; the iteration rows' reference-machine run is carried to VER-20. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### ECS-31 A restore decodes every row before it changes the world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ECS-22 | done |

**Goal.** Off the P3b → P4 gate. Filed by the ECS-22 done ruling (`reviews/done-sweep/batch22-ruling-a.md` A7, F1), from ECS-22's
Still open item. A snapshot row that fails to decode after the name check stops a restore
part-way, with the entity state already restored. A save or snapshot is outside bytes, so a
damaged one leaves the world half-restored. Decode every row first, and change the world only
when all of them decode.

**Tests.** A snapshot whose last row is damaged fails, and the world is unchanged.

**Spec.** [ecs.md](../../modules/core/ecs.md) (snapshots).

**Built.** Codecs decode a column's rows against the snapshot's entity count without the world, returning a staged insert. `restore_ron`, `restore_ron_known` and `restore_column` decode every row of every column before the entity state changes, then apply. Rows for entities the snapshot marks dead are decoded too, so a damaged row there now fails the restore, which the old code skipped: stricter, on purpose. Test: `tests::a_damaged_last_row_fails_the_restore_and_leaves_the_world_unchanged` (fails on the old code).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row ECS-31; record `reviews/done-sweep/ECS-31.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### ECS-32 Waves never run a system before its predecessors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` S5, `reviews/p4m-b5-pr695-review-b.md` N2). `World::pack` (`euc_ecs/src/lib.rs`) puts each system, in topological order, into the first wave whose members it does not conflict with, and never checks the waves after it. A system can land in a wave before its ordering predecessors, and before a system it conflicts with. With A writing `x`, B reading `x` and writing `y`, and C reading `y`, `ExecutorMode::Parallel` runs A, C, B while `Deterministic` runs A, B, C, against the spec's "the two modes leave the same world". Every anchor in the engine has the same exposure (ANIM-21's `anim.evaluate` after `physics.sync_out` among them). Latent: no engine world runs `Parallel` outside tests and benches. Place each system no earlier than one past the latest wave holding one of its predecessors or a system it conflicts with. A person may promote this if P4 games are meant to run `Parallel`.

**Tests.** The A/B/C case; an `add_system_after` pair with disjoint access; `Parallel` equal to `Deterministic` over the headless fixture, and ANIM-21's `animation_runs_after_physics_sync_out` under both executors.

**Built (review).** `World::pack` in Parallel mode places each system at one past the latest wave holding one of its ordering predecessors (`order_edges`) or an earlier system in `order` it conflicts with. Tests: `tests/waves.rs` (the A/B/C case gives `[[a],[b],[c]]` and both modes agree; a system added after another runs in a later wave; an unconstrained system keeps its parallelism), the headless fixture already compares the two modes, and `euc_gameplay/tests/animation.rs` checks `animation_runs_after_physics_sync_out` under both executors.

**Spec.** [ecs.md](../../modules/core/ecs.md) (schedules and executors).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, reviewed in batches 5 and 6a (`reviews/p4m-b5-pr695-review-a.md`, `-b.md`, `reviews/p4m-b6a-pr706-review-ecs.md`), B1 fixed on main and B2 answered by the full ci; the four ignored batch 5 tests passed in release (`ci-logs/done-sweep/extra-b27-benches.log`); record `reviews/done-sweep/ECS-32.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ECS-33 A parallel wave's own allocations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | KERN-34 | done |

**Goal.** Filed by the KERN-34 plan ruling (`reviews/p4m-b14-plan-ruling.md`, K6). Since KERN-34 a parallel wave's kernel jobs allocate nothing (`tests/wave_alloc.rs`: a warm wave on a reserved pool makes exactly the allocations the same wave makes with no pool). What is left is the ECS's own. Remove the schedule's per-run waste and every allocation on the iteration path: (a) cache the plan; (b) reuse the run's lists; (c) spawn each call as it is prepared, with no list of calls; (d) query iteration allocates nothing, in every executor mode and on every path that iterates. Left to ECS-35: what is still allocated per run, the prepared call's box, the claim lists and `Pool::new`'s lists.

Amended by the ECS-33 scope ruling (`reviews/p4m-ecs33-scope-ruling.md`): a trace showed most of a warm run's allocations were the replan, the run's lists and query iteration, and the rest needs a change to how system parameters are fetched, which is ECS-35. The original Tests line ("0 allocations a warm run") moved to ECS-35.

**Tests.** `wave_alloc.rs` pins a warm schedule run's count exactly, `F + P·n` at 2, 4 and 8 systems in one wave, on a reserved pool in every pool mode and with none, with `boxed_spawns` 0, and the Deterministic executor's count; a comment names ECS-35 as the WP that brings them to 0. A separate test pins 0 allocations for iteration alone (`iter`, `iter_mut`, `get`, `get_mut` of a function system's `Query`, over table and sparse components), counted inside the system body, under both executors and through the one-system path. A plan-cache test checks the cached plan against a fresh one as systems are added between runs, in both modes, with an exclusive system that runs another schedule from inside its body. `bench_schedule_500_systems` before and after.

**Spec.** [ecs.md](../../modules/core/ecs.md) (schedules and executors).

**Built.**
- **The plan is cached.** Each schedule's order and waves (and the names `last_plan` shows) are planned once per (label, mode) and kept until `schedule_version` moves; every system push bumps it. Whether a system is a function system is recorded at push, so a plan made while a system's body is out of its slot (an exclusive system running a schedule) is the same plan. A run takes its plan out and puts it back, so a nested run of the same schedule plans its own copy.
- **The run's lists are reused.** The ran, sync and wave-slot lists live in the world between runs; the sync point drains them. The ran list is sorted with an unstable sort, which never allocates (each system runs once a run, so the keys are distinct).
- **No list of calls.** Each wave call is prepared just before it is spawned, inside the job scope.
- **Iteration borrows the claim.** A function system's `Query` iterates its claimed lists in place (`QueryIter` gains the claim's lifetime, `QueryIter<'w, 'c, D, F>`); `get` and `get_mut` walk only their archetype's span. The pool's and a claim's column lists are sized up front, one allocation each.
- **Counts.** A warm run in one parallel wave makes `2 + 3·n` allocations (the wave's pool: 2; per system: its call's box and its claim's two lists), on every pool mode and with none; the Deterministic executor makes `5·n` (each system's own pool too). Iteration makes 0 once each thread's ECS-25 slot pool is warm.
- **Bench.** `bench_schedule_500_systems` (release, cloud container): 2.6 to 3.2 µs a system before, 0.34 to 0.37 µs after.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A9, #924 (`6272c856`): merged tree 9f786766 = the approved head d1bcc548 (`reviews/p4m-pr924-review.md` addendum, every condition met); record `reviews/done-sweep/ECS-33.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### ECS-34 Read a tick's events without copying them

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | NETC-49 | done |

**Goal.** Filed by NETC-49's done ruling (`reviews/done-sweep/batch-m2-ruling.md`, the #709 review's N4).
`World::read_events::<ShotImpact>()` copies the tick's events into a new `Vec` once a tick for
each melee weapon with an open swing: an allocation on the server's steady tick, which the
gameplay-networking spec records and anti-cheat.md lists for the gather too, but no WP owns. Add
a borrowing event reader (`World::events_iter::<E>()`) or a reused scratch buffer, and move those
callers to it.

**Tests.** A server tick with open melee swings allocates nothing (an allocation-counting test as
in `euc_replication/tests/alloc.rs`); the gather's copy is gone too.

**Spec.** [ecs.md](../../modules/core/ecs.md) (events).

**Built.** No new ECS API: the borrowing reader already exists, `World::events::<T>()`
(BEH-20). Its callers on the server's steady tick move to it:
- **Melee** (`euc_gameplay_net`). `outcome::swing_hits_from_impacts` reads the tick's
  `ShotImpact`s in place and gathers the swing's targets into a buffer `PendingOutcomes` keeps
  between ticks (`swing_targets`), then counts each as `swing_hit` did; the weapon step calls it
  where it copied the events.
- **The visibility gather** (`euc_anticheat`). `visibility_gather` reads `GameplayLoudness` in
  place. It also took `VisibilityFrame` out of the world and put it back each tick, which boxed
  a new resource every tick; it now takes the frame's contents in place (`mem::take` through
  `resource_mut`) and writes them back, so its noise list keeps its capacity.
- **Line of sight** (`euc_anticheat`). `LosSampler::inspect` counts and walks the
  tick's `HitResolved` rows in place.

Not moved: netcode's server send copies the tick's `FireOutcome`s (`euc_netcode/src/plugin.rs`),
because they outlive the world lock it reads them under; tests and tools callers keep
`read_events`.

**Tests.**
- `euc_gameplay_net` `tests/swing_alloc.rs` (its own binary, a counting allocator):
  `SwingImpactProbe` (`tools`) keeps 32 swings open, each hitting the same 4 targets every
  tick. After the first tick, 600 ticks of reading the impacts allocate nothing, and each swing
  counts each target once.
- `euc_anticheat` `tests/alloc.rs`: the visibility pass now counts the gather too, with four
  shots' noises every tick, and allocates nothing.
- `euc_gameplay_net` `outcome::tests::a_swing_counts_only_its_own_impacts` (review C1): two
  swings hit disjoint targets, then one hits nothing new; each counts exactly its own, which
  fails with the buffer's `clear` removed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 9: MARK (security sign-off for `euc_anticheat` given here); record `reviews/done-sweep/ECS-34.md`; built in #978 (f8a34e36); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Security sign-off for `euc_anticheat` in the ruling.

### ECS-35 A warm schedule run allocates nothing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | ECS-33 | done |

**Goal.** Filed by the ECS-33 scope ruling (`reviews/p4m-ecs33-scope-ruling.md`, Q3). After ECS-33 a warm schedule run still makes `2 + 3·n` allocations in a parallel wave (`5·n` one system at a time): the wave's pool lists (`Pool::new`), each system's claim lists, and the boxed call `RunSystem::prepare` returns. Remove them with no `unsafe`: (1) each system's query keeps its matched archetype and column indices (plain `usize`) in its own state, updated when the archetype count grows, instead of rebuilding its claim lists each run; (2) the `'w` references a run still needs go in buffers the system owns, reused between element types by the in-place `collect` of an empty `Vec` (ECS-25's precedent; a std implementation detail the pinned count notices if it stops holding, commented beside the code); (3) no box for the prepared call: the job captures `&mut dyn RunSystem` and its slot and calls a method that runs with the prepared parameters, keeping `spawn_inline`'s compile-time check. A short plan before code shows the `SystemParam` and `RunSystem` signature change; `SystemParam` is public API, so the PR notes it for human review. The lifetime-erased route (raw pointers, transmuting for reuse) needs a plan ruling first, the module's human review for `unsafe`, invariant 7, one module in `MIRI_PATHS`, Miri many-seeds and Tree Borrows at the committed head, and a test that moves the `World` between runs.

**Tests.** `wave_alloc.rs` asserts 0 allocations a warm run on a reserved pool, in every pool mode, with `boxed_spawns` still 0. `param_iter_alloc.rs`'s job-pool case lets each thread's iteration allocate once, the per-thread slot-pool fill of ECS-25, and fails any thread that allocates twice; so it cannot tell a once-per-thread allocation bug from that fill. Once a warm run allocates nothing, that case also asserts 0 on every thread (the #924 review). The Parallel and Deterministic agreement, the order goldens and the determinism double run are unchanged.

**Spec.** [ecs.md](../../modules/core/ecs.md) (schedules and executors).

**Built.** Provisional on: ECS-33 (done).
- **Signature change (public API).** `SystemParam::fetch(state, pool: &mut Pool<'w>, info)` becomes two steps: `claim(state, pool: &mut Pool<'w>, prepared: &mut Prepared<'w>, info)` (new, default no-op), on the scheduling thread in wave order, takes the run's columns and resources from the wave's pool into the system's `Prepared`; `fetch(state, prepared: &mut Prepared<'w>, info)`, on the system's job, builds the parameter from it. `Prepared<'w>` is new and exported; `RunInfo` is now `Copy`. The crate-private `RunSystem::prepare` returns `Option<Prepared<'w>>` instead of `Option<Box<dyn FnOnce() + Send + 'a>>`, and `RunSystem::run_prepared(&mut self, Prepared<'_>)` runs the system with it.
- **(1) Query state.** `QueryState` keeps, beside its matched archetypes, the positions of the columns its claim takes in each (plain `usize`), extended as archetypes are matched and cleared with the matches, so a claim takes only those columns and never scans a table.
- **(2) Owned buffers, no `unsafe`.** The pool's lists live in the world (`PoolBuffers`), each query's claim lists and one sparse `&mut T` slot buffer per sparse set in its state (`ClaimBuffers`), and each system's `Prepared` lists in the system, all kept empty between runs and moved between lifetimes by `query::recycle`, an in-place `collect` of an emptied `Vec` with a compile-time layout check (ECS-25's precedent, now shared with its slot pool). The comment beside `recycle` says it relies on a std implementation detail and that the pinned counts notice if it stops holding. A `Query` and the `Pool` give their lists back when dropped. A system's sparse `&mut T` iteration fills its query's own slot buffer, not the thread's pool, so it allocates nothing on a thread that has never run it; other `QueryState` iteration keeps the per-thread pool.
- **(3) No box.** Each wave slot gets a place for its prepared run from a list the world keeps; the job captures the slot (which holds the system) and that place, and calls `run_prepared`. The capture is two references, inside KERN-34's slot, and still goes through `spawn_inline`'s compile-time check. Each system is still prepared just before its job is spawned.
- **Counts** (`tests/wave_alloc.rs`, debug, cloud container). Before: `2 + 3·n` a parallel wave (8, 14 and 26 at 2, 4 and 8 systems) on every pool mode and with none, and `5·n` with the Deterministic executor (10, 20, 40). After: 0 in every case, with `boxed_spawns` 0. A second wave of a sparse `&mut T` writer with `Res`, `Local` and `Commands` beside a filtered table reader with `ResMut` also makes 0, in every pool mode and both executors.
- **Tests.** `wave_alloc.rs` asserts 0 as above. `param_iter_alloc.rs` asserts every window clean on every thread in every case (its once-per-thread allowance is gone), and adds a case warmed with no pool and counted on a fresh 3-worker pool, so a worker's first run is counted; with the query-owned slot buffer disabled it fails (3 allocations in the first window). The order goldens (`waves.rs`, `parallel.rs`), the Parallel and Deterministic agreement and the determinism double run (release, 1 and 4 workers, threaded and shuffled) are unchanged, and the fixture run still diverges.
- **Bench.** `bench_schedule_500_systems` (release, cloud container): about 220 ns a system before, 213 ns after.

Still open:
- Person check (accepted, `reviews/p4m-pr932-review-ecs.md`): "euc_ecs public API (SystemParam claim/fetch split, Prepared export, RunInfo: Copy), ECS-35 65c14b39f: approved, architect sign-off given (delegated reviewer, per standing delegation)." The review's C1 is done here: `wave_alloc.rs` also counts the single-thread deterministic and the shuffle pools, at 0.
- ECS-33 is done (#952), so this WP is marked after it.
- `cargo test -p euc_ecs --all-features` fails `headless::determinism::a_wave_order_dependence_fails_the_shuffled_run` on main 3476242e as well: `--all-features` turns on the test-only `determinism-fixture`, whose divergence the test then reports first. Not changed here; the suite passes with `--features tools` (ECS-36).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-a.md` A3: MARK; record `reviews/done-sweep/ECS-35.md`, built in #932 (`4647f1d7`), approved in `reviews/p4m-pr932-review-ecs.md` (C1 met in ba2be270), merged tree = final head 11759f58 (`ci-logs/p4m/batch6-11759f58-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### ECS-36 `cargo test -p euc_ecs --all-features` is green

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | — | done |

**Goal.** Filed by the #932 review (`reviews/p4m-pr932-review-ecs.md`, C2). With
`--all-features`, the test-only `determinism-fixture` feature is on. Its nondeterministic system
diverges before the order mutation that `headless::determinism::a_wave_order_dependence_fails_the_shuffled_run`
expects to catch, so the test fails, on main as well. The gate is unaffected: xtask turns the
feature on only for its own fixture run.

**Scope.** Gate that test with `#[cfg(not(feature = "determinism-fixture"))]`, or make it match
the fixture's divergence, so that `cargo test -p euc_ecs --all-features`, and any workspace
`--all-features` run, passes. The fixture's own run in `xtask determinism` still fails as it
should.

**Done when.** `cargo test -p euc_ecs --all-features` passes, and `cargo run -p xtask -- ci`
passes.

**Spec.** [ecs.md](../../modules/core/ecs.md) (determinism).

**Built.** `headless::determinism::a_wave_order_dependence_fails_the_shuffled_run` is
gated with `#[cfg(not(feature = "determinism-fixture"))]`: with the fixture on, its own
nondeterministic system diverges at tick 1, before the order mutation the test expects, so the
test has nothing to show in that build. The fixture's run in `xtask determinism` is unchanged
and still fails as it should. `cargo test -p euc_ecs --all-features` passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/batch56-ruling.md` B1: MARK; `cargo test -p euc_ecs --all-features` passes (`reviews/p4w-pr991-review.md`; `ci-logs/sweep2/extra-b56-ruler.log`); built in #991 (`abbbbfe24`), merged tree = #991's head (`e1953222`), on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check", with Miri) and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"), both holding #991 and accepted for batch 56 by `reviews/done-sweep/batch55-ruling.md` ("The same log releases batch 56's holds"). It has no dependency.

### ECS-37 Page-thread systems and resources

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-43 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** In a threaded web build, a system that touches a JS-backed resource must not run on a
worker. These include:

- the RHI's handles (RHI-39);
- audio streams that hold a WebCodecs decoder;
- the WebTransport socket;
- the `fetch` drivers.

Add a way to mark a resource or system as page-thread. The executor then runs such systems on the
page's thread, through KERN-33's page-thread lane or inline in the wave. On native and in the
single-threaded build the mark changes nothing. The ruling is `reviews/kern33-threads-ruling.md`
(Q3).

**Tests.**

- A wave with a page-thread system and parallel systems: the marked one always runs on the
  spawning thread, and the others are unchanged.
- The schedule's deterministic order is unchanged.
- No allocation is added to a wave (`wave_alloc.rs`).

**Done when.**

- The engine's own JS-backed resources are marked.
- The ECS spec's Implementation status is updated.

**Spec.** [ecs.md](../../modules/core/ecs.md) (executor).

### ECS-38 Entity templates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-22 | todo |

**Conditions (PR 1087 ruling, 2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** `euc_ecs` keeps entity templates at
layer 0 (no networking or asset dependency), and a template's defaults have one canonical
encoding, so the hash REPL-19 puts in the `Hello` is the same on every build of the same
templates.


**Scope.** The spec's "Entity templates": the RON and cooked asset form of a bundle (component
values by reflected type path), loaded through the asset pipeline, and
`World::spawn_template(&EntityTemplate)` (and `SpawnCommands::spawn_template`) that inserts its
values, refusing an unregistered type. A template's default values are encoded once at load in
`euc_reflect`'s binary form, so replication (REPL-19) can delta against them and hash them. The
`ecs.spawn` tool's `template_asset` argument uses it. Prefabs (hierarchies) build on it later.
Filed by REPL-19's expansion, which depends on it.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Data formats: Entity templates; Agent surface).

### ECS-40 A binary snapshot of column blobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-30 | todo |

**Scope.** Filed by ECS-30. `World::snapshot_binary` writes `snapshot_ron`'s text behind an
`MSNP` header, so `bench_snapshot` (100k entities × 6 components, 8 ms hard limit) measures text
encoding at about 210 ms. Write the format the spec's Data formats section describes: per
archetype, the component id list, then each column as a blob in `euc_reflect`'s binary encoding,
as `MSNP` version 2, with version 1 still read. Restore decodes every row before it changes the
world (ECS-31's rule).

**Spec.** [ecs.md](../../modules/core/ecs.md) (Data formats: WorldSnapshot (binary); Performance budgets).

### ECS-41 Spawn a bundle in one archetype move

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-30 | review |

**Scope.** Filed by ECS-30. An entity built by inserting five components one at a time makes five
archetype moves, each boxing and unboxing every value it already has, so `bench_spawn_batch` is
126 ms against a 6 ms limit. Add a bundle insert (`World::insert_bundle` and `Commands`'s spawn
with a bundle) that finds the final archetype once and writes each value straight into its
column, and move the bench to it.

**Goal.** Several components go on an entity in one move, and nothing but the time tells it from
the single inserts.

**Read first.** `reviews/p5/batch4-ruling.md` point 8 (no new `unsafe` without a ruling); ECS-17
(hook order), ECS-26 (command order), ECS-45 (moves); `euc_ecs/src/storage.rs`, `World::insert`,
`src/hooks.rs`, `Commands` in `src/system.rs`.

**API.**

```rust
/// Tuples of 1 to 12 components, in order. Sealed.
pub trait Bundle: Send + 'static {}
impl World {
    /// Stops at the first refusal; what was stored before it stays.
    pub fn insert_bundle<B: Bundle>(&mut self, entity: Entity, bundle: B) -> Result<(), EcsError>;
}
impl Commands<'_, '_> {
    /// Drops a refused component and inserts the rest, as an `insert` for each does.
    pub fn insert_bundle<B: Bundle>(&mut self, entity: Entity, bundle: B);
}
impl SpawnCommands<'_, '_> {
    pub fn spawn_bundle<B: Bundle>(&mut self, bundle: B) -> Entity;
}
```

**Steps.**
1. Split a bundle into runs: neighbouring table components without hooks, each type once. Any
   other component (sparse, hooked, `ChildOf`, `EntityGuid`, a relation, a type named again) goes
   through `World::insert` at its place, so its hooks see what they would have seen.
2. Store a run in one move: carry the row's columns over, then push each new value, or swap a held
   one, in its column. Drop replaced values last.
3. Keep each run's plan in the table it starts from, dropped with ECS-45's remembered moves. Make a
   plan by walking the tables the single inserts would, so tables, their order and edges match.
4. Move `bench_spawn_batch` to `spawn_bundle`.

**Tests.** `src/bundle_tests.rs`:
- `a_bundle_leaves_the_world_single_inserts_leave`: 400 seeds of 60 steps over 12 bundle shapes,
  at once and through commands, with hooks that queue inserts, removes, bundles and despawns,
  refusals, dead entities and reserved ids. After every step the result, hook calls, removal
  records, tables, rows, ticks, edges, sparse sets, guid index and values equal the single inserts'.
- `a_bundle_is_stored_in_one_move`: the tables passed over never held a row.
- `every_value_drops_once_and_a_panicking_drop_leaves_rows_whole`.
- `a_restore_forgets_plans_into_the_tables_it_drops`.
- `a_spawned_bundle_matches_spawn_with`, under both executors.

**Done when.** `cargo test -p euc_ecs`; `bench_spawn_batch` measured before and after, and its
remaining cost named if it is past its limit; `cargo run -p xtask -- ci`.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Commands; Performance budgets).

**Built (review).** As above, in `euc_ecs/src/bundle.rs` and `src/storage.rs`, with no `unsafe`.
Provisional on: ECS-45 (`review`), whose moves this builds on.

**Measured** (release, medians of 15, the binaries run in turn three times on a 4-core container
that other builds were using):

| Row | Before | After | Hard limit |
|---|---|---|---|
| `bench_spawn_batch` | 35.6 to 37.4 ms | **12.9 to 15.8 ms** | 6 ms |

The row is still past its limit. Much of what is left is not the archetype move: a stand-in that
boxes 100k closures of the same values and runs them into plain `Vec`s, with no ECS, takes 8.1 to
10.6 ms in the same runs. By instruction count, of about 1,520 an entity, allocating and freeing
(its boxed command, mostly) is about 400, the five column pushes about 350 and the insert's own
bookkeeping about 350.

Choices made here, and why:
- **Tables passed over are still created, empty.** The single inserts create them, and query order
  follows table order, so skipping them would change the order systems see entities in.
- **A refusal.** `World::insert_bundle` stops, as `?` after each insert does; the commands go on, as
  separate commands do.
- **Replaced values are dropped once their run is stored**, not one by one, so a `Drop` that panics
  leaves the row whole. This is the one difference from the single inserts.
- **Tuples only.** A `Bundle` derive waits for `euc_ecs_macros`.

The engine has no required components, so there is nothing to keep for them; when they are built,
a bundle must match them too.

Still open:

- Person check: ECS-41: run `bench_spawn_batch` on the reference machine, against
  the 6 ms hard limit. The batched spawn is ECS-46 (review).

### ECS-46 Batched spawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-41 | review |

**Goal.** Filed by `reviews/p5/batch5-ruling.md`. `spawn_batch` takes many bundles of one type in one
command, plans once and reserves its columns once. The world it leaves is what `spawn_bundle` for
each would leave. No new `unsafe` without a ruling. Report `bench_spawn_batch` both ways.

**Change.** `euc_ecs`: `src/bundle.rs`, `src/storage.rs`, `src/system.rs`, `src/bundle_tests.rs`,
`tests/bench.rs`.

**API.**

```rust
impl SpawnCommands<'_, '_> {
    pub fn spawn_batch<B: Bundle>(&mut self, bundles: impl IntoIterator<Item = B>) -> Vec<Entity>;
}
```

**Steps.**
1. The ids are reserved when it is called, in order, and one command stores every bundle.
2. The first bundle goes in alone and makes the plan (ECS-41). The rest move to the final table row by
   row, then each column grows once and every value is pushed.
3. That needs the whole bundle to be one run and the entities to stand in the table without columns.
   A bundle with a sparse, hooked or relation component, `ChildOf` or `EntityGuid`, or that names a
   type twice, is stored one at a time, as `spawn_bundle` does.

**Tests.** `a_batch_leaves_the_world_single_spawns_leave`: 150 seeds of 12 schedules, both executors,
nine bundle shapes among despawns, bare spawns and later inserts; ids, tables, rows, ticks, hook
calls and removal records equal the single spawns'. `a_batch_stores_every_value_once`: 10,000 across
chunks, one entity dead; every value drops once.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs`; `bench_spawn_batch` measured both ways.

**Built (review).** As above, with no `unsafe`. Provisional on: ECS-41 (`review`).

**Measured** (release, medians of 15, run in turn three times on a 4-core container with nothing else
running; 100k entities of five components):

| | As a batch (`bench_spawn_batch`) | A `spawn_bundle` each (`bench_spawn_bundles`) | Hard limit |
|---|---|---|---|
| Time | **7.3 to 7.4 ms** | 14.8 to 15.7 ms | 6 ms |

The row is still past its limit here. By instruction count, pushing the values is 31% of what is left,
the locations and the moves out of the table without columns 29%, and making the entities 14%.

Still open:
- Person check: ECS-46: run `bench_spawn_batch` on the reference machine, against the 6 ms hard limit.
  This replaces ECS-41's.
- A batch still passes through the table without columns, so that systems see the tables, rows and ids
  single spawns give. Going straight to the final table would save that move and is not done.
- World partition's cells do not use it: their entities differ in shape and carry `EntityGuid`.
- `xtask ci` was not run for this WP alone.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Commands; Performance budgets); ECS-41.

### ECS-42 Chunk-wise query iteration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-30 | todo |

**Scope.** Filed by ECS-30. A query's row loop costs about 80 instructions a row, against 6 for a
plain slice loop, because each row checks presence, finds its chunk and stamps its change tick
one by one. For table columns, iterate each chunk as slices (with the change ticks written as one
slice) and keep the per-row path only for sparse columns and filters. Target: `bench_iter_simple`
within 1.5 times a plain loop on the same runner.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Queries; Performance budgets).

### ECS-43 Relations in world snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ECS-13 | review |

**Goal.** A world's relations survive every world snapshot: RON, `MSNP`, an agent session's restore
and a plugin swap, and two worlds that differ only in a relation do not hash the same.

**Scope.** Filed by `reviews/ecs13-ruling.md` section 7. A built-in column per hooked relation
kind, named `R::NAME`, written only while a live entity holds it; rows are the target's
`Entity::to_bits` in 16 hex digits (as `ChildOf`), and the columns are in `schema_hash`. Restores
check each column first (target alive in the header, not the entity itself; else
`EcsError::Snapshot`, world unchanged), then insert through the hooks in index order.
`restore_ron` refuses an unregistered kind, `restore_ron_known` skips and names it, and a plugin
swap keeps relations; a kind's `NAME` may not equal a reflected name. A world with no relation
snapshots byte for byte as before (pinned); the MSNP version is unchanged by it (ECS-40 owns the binary format); the state view and the hash see
relations. ECS-14 checks, when it is expanded, whether shard handoff needs this.

**Read first.** `reviews/ecs13-ruling.md` sections 3 and 7; `src/hierarchy.rs` (the `ChildOf`
column), `src/relation.rs`, `World::snapshot_ron_of`, `restore_ron` and `restore_ron_known` in
`src/lib.rs`; `reviews/p5/game16-ruling.md` (saves hold no world snapshot, so their format is not
touched).

**Change.**
- `src/hierarchy.rs`: the `ChildOf` column's writer and row checks become shared functions for any
  column of links; `ChildOf` adds its cycle check on top. Its bytes do not change.
- `src/relation.rs`: a kind that joins the hook table also adds a `Codec`, as a registered component
  does, to a list of the world's in `NAME` order. Its rows are written only while a live entity
  relates through it; a restore checks them against the header, decodes them and stores them
  through the hooks. No new kind of holder, so the code pin check's list does not change.
- `src/lib.rs`: columns are `EntityGuid`, `ChildOf`, the kinds in `NAME` byte order, then the
  components in registration order. The schema hash reads the same names in the same order. Both
  registrations of a component refuse a kind's name, and a kind refuses a component column's.

**Tests** (`tests/relations.rs`): `relations_survive_every_restore`,
`relation_columns_are_in_name_order_before_components`, `world_without_relations_snapshots_as_before`
(a hash taken before this WP), `state_hash_and_schema_hash_see_relations`,
`restore_refuses_bad_relation_columns`, `an_unregistered_kind_is_refused_or_skipped_by_name`,
`a_kind_cannot_share_a_components_column`. They replace `snapshot_restore_leaves_no_relations`, which
pinned the gap this WP closes. In `euc_script`:
`a_swap_keeps_relations_of_kinds_the_new_plugin_registers`.

**Done when.**
- `cargo test -p euc_ecs -p euc_script`.
- The tests of the crates that write or read world snapshots, or saves: `euc_gameplay` (with
  `--features world`), `euc_replication`, `euc_netcode`, `euc_verify`, `euc_verify_harness`,
  `euc_engine_mcp`, `euc_physics`, `euc_voxel_net` and `euc_gameplay_net`.

**Review.** No world without a relation changes a byte; a bad column leaves the world as it was; no
snapshot shows the order a world met its kinds in.

**Built (review).** As above.

Provisional on: ECS-13 (`review`).

Choices made here, and why:
- **A name clash panics, both ways round**, in release builds too, as two kinds with one name do. A
  silent return would leave a component out of every snapshot.
- **The clash is on column names.** A reflected component's column is its type path, so a kind named
  `Hit` and a component `game::Hit` can share a world.
- **A kind must be known to the world a snapshot is restored into.** A kind first met when something
  related through it is known only to that world. So a game or plugin calls
  `World::register_relation` where it registers its components; a swap names a kind the new plugin
  does not register among the types it dropped.
- **An `MSNP` or RON snapshot from before this WP** still restores: it has no relation column, so
  its world has no relations.

Still open:
- Renaming a kind drops the relations of older snapshots; there is no alias. Snapshots are not a
  persistent format, so nothing kept on disk by the engine is affected.
- `Relation<R>` is not reflected, so `ecs_get` and `ecs_set` do not read or write one by name.
- A state hash walks the entities once per kind the world knows. No bench covers it, as no engine
  crate uses a relation yet.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Relations; Data formats); ECS-13, ECS-16.

### ECS-44 More than one target per kind

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | M | ECS-43 | todo |

**Scope.** Filed by `reviews/ecs13-ruling.md` section 7. Flecs-style pairs: one source holds
several targets of one relation kind. Start only when a module spec names a consumer. Until then,
a game uses one kind per role, or an intermediate entity.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Relations; Evolution path v3); ECS-13.

### ECS-45 Despawn and archetype-move costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-30 | review |

**Scope.** Filed by the delegated review that marked ECS-30 (`reviews/done-sweep/sweep9-ruling.md`
row 6). After ECS-30, `bench_despawn_batch` is 10.3 ms and `bench_despawn_tracked` 13.6 ms against
a 4 ms limit, and `bench_archetype_move` is 192 ns against 120 ns (release, a 4-core container).
Profile each, fix what the engine costs (per-row work in `drop_row` and `remove_from_storage`, the
removal log's per-despawn work, the move's per-column copies), and log the rows before and after.
The limits stay absolute for the reference machine; none is raised.

**Done when.** The three rows are within their limits on the container, or each one past its limit
is profiled with the remaining cost named and brought to a person; `cargo run -p xtask -- ci`
passes.

**Spec.** [ecs.md](../../modules/core/ecs.md) (Performance budgets).

**Built (review).** An archetype move takes each value from its column straight to the other
table's (`Column::move_row`), where it was boxed once a column, and each table remembers the table a
move with or without one type leads to (forgotten when a whole-world restore drops tables or
edges). The two tables are borrowed at once with `get_disjoint_mut`; no `unsafe`. A despawn skips the
hook walk when its table holds no hooked type, an answer kept a table and worked out again when a
type is hooked. The removal log is a ring of three arrays, 18 bytes a record where it was 24, and
writes a despawn's records in one call; its memory is written when tracking starts (about 1.2 MB at
the default capacity, about 19 MB at the largest), not faulted in on a tick. `remove` drops the
removed value last, so a panic in its `Drop` leaves every other row whole.

| Row (release, 4-core container, medians) | Before | After | Limit |
|---|---|---|---|
| `bench_archetype_move` | 138 to 144 ns | 52 to 54 ns | 120 ns |
| `bench_despawn_batch` | 6.6 to 6.9 ms | 3.7 to 3.8 ms | 4 ms |
| `bench_despawn_tracked` | 9.4 to 9.9 ms | **5.0 to 5.2 ms** | 4 ms |

Both binaries ran in turn, three times (`ci-logs/ecs45/bench.log`). `bench_despawn_batch` is at its
limit on this machine, not inside it: another run gave 4.00 ms. `bench_despawn_tracked` is past its
limit. Its remaining cost: about 37 ns an entity is the despawn itself, mostly its five columns'
swap-removes (a virtual call each, 45 to 65 instructions), and about 13 ns is writing its five
records. `bench_spawn_batch` (ECS-41's row) fell from about 95 to 32 ms as a side effect.

**Ruling.** `reviews/p4-followups-ruling.md`, points 1 and 2 (Decision Maker, 2026-12-21): accepted with the tracked row past
its limit and no limit changed; going further is a batched despawn API, filed only if the reference
machine misses 4 ms too.

**Tests.** `tests.rs`: `an_archetype_move_keeps_values_and_ticks_and_drops_only_what_is_removed`,
`a_restore_forgets_moves_into_the_tables_it_drops`,
`a_type_hooked_later_still_runs_its_hooks_on_despawn` and
`a_panic_dropping_a_removed_value_leaves_every_row_whole` (it and the restore test fail without
their fixes); `removals.rs`: `the_ring_matches_a_queue`.

Still open:

- Person check: ECS-45: run `bench_despawn_batch` and `bench_despawn_tracked` on the reference
  machine (carried to VER-20).
- `World::despawn` drops values in the middle of its row removal, so a component whose `Drop` panics
  leaves the row half removed. It was so before this WP.

## Module rules for implementers

From the module spec's invariants; put them in every ECS prompt.

1. A system never runs at the same time as a system whose access conflicts with it.
2. Structural changes happen only at sync points.
3. An `Entity` is never reused with the same generation.
4. Command application order is system order, then submission order.
5. No allocation on the iteration hot path.
6. No third-party ECS type in the public API.
7. Every `unsafe` has a `// SAFETY:` comment and a test.
