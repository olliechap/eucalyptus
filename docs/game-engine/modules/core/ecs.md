# ECS (`euc_ecs`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | core |
| Layer | L0 Foundation |
| Crate(s) | `euc_ecs`, `euc_ecs_macros` (derives and system macros) |
| Depends on | [runtime-kernel](runtime-kernel.md), [memory](memory.md), [reflection](reflection.md), [diagnostics](diagnostics.md) (tracing only) |
| Used by | Every L1+ runtime module; editor and tooling through worlds and snapshots |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

> Reference example: this doc shows the depth, structure and tone every module spec should match.

## Implementation status

**Done.** Archetype tables (16 KB chunks, 64-byte aligned on `euc_memory`'s `AlignedBlock` and charged to the `Ecs` tag, in `src/chunk.rs`, the crate's only `unsafe`; add/remove edges), sparse sets, generational entities with an O(1) live count, resources, change ticks, deferred commands, double-buffered events, the seven schedules, `ChildOf` cascade, RON snapshots and an uncompressed `MSNP` binary snapshot, and the system graph on `World::agent_surface`. Systems declare reads and writes, and `add_system_before` and `add_system_after` order a `Tick` system around a named one. The parallel executor mode packs them into conflict-free waves and records the plan. `map_parallel` runs a per-component map on kernel jobs. Typed queries (ECS-02): `world.query::<D>()` and `query_filtered::<D, F>()` give a `QueryState` over `Entity`, `&T`, `&mut T`, `Option` of those and tuples of up to eight, filtered by `With`, `Without`, `Added` and `Changed` in tuples of up to four. It caches matched archetypes and checks only new ones, works with sparse components (a sparse `&mut T` fetch splits rows off the column without collecting it per call, so `iter`, `iter_mut`, `get_mut` and `for_each_chunk` allocate nothing after warm-up, ECS-25), refuses `&mut T` twice or `&T` with `&mut T`, and has `iter`, `iter_mut`, `get`, `get_mut` and `for_each_chunk`. A row fetched through `&mut T` is marked changed. Each iteration runs at the world's change tick and moves it on, so `Changed` sees every write since the last iteration except the query's own. The query code has no `unsafe`: columns are split off the world's tables. Every column keeps an added tick as well as a changed tick. `entities_with` and `entities_with_both` are deprecated. Function systems (ECS-03): `World::add_fn_system` takes a function whose parameters (`Query`, `Res`, `ResMut`, `Commands`, `EventReader`, `EventWriter`, `Local`, up to nine) declare its access, or an exclusive `FnMut(&mut World)` that conflicts with everything. The planner reads that access, two parameters that conflict are refused with an error naming the system and the type, and each run claims its columns and resources from a pool split off the world, again without `unsafe`. `Commands` and `EventWriter` buffer and apply at the sync point in system order, then submission order, and each run writes at its own change tick. Systems added with `add_system*` keep their hand-written names and conflict with every function system. Parallel waves (ECS-04): with `ExecutorMode::Parallel` and a kernel pool from `World::set_job_system`, a wave of function systems runs at once inside `JobSystem::scope`, one kernel job per system named after it, so the kernel's profiler hooks time each one. One pool split off the world hands each system its claimed columns and resources, so the waves need no `unsafe` either: the planner's conflict check is what keeps the claims disjoint, and a claim that would overlap panics instead. Waves of `add_system*` systems and exclusive systems still run one at a time, because they take the whole world. The sync point applies in schedule order whichever mode ran, so the two modes leave the same world, and a system's panic reaches the caller as `system <name> panicked: <message>`. `Event` types are now `Sync` too, since readers share the queues across jobs. Entity reservation (ECS-06): `World::reserve_entity(&self)` and the `Sync` `EntityReserver` hand out ids from one relaxed atomic counter, free slots first, so systems running at once reserve without a lock. `SpawnCommands::spawn` (on `Commands` until ECS-26) reserves now and returns the id (`spawn_with` also runs a builder at the sync point); reserved entities come alive at the next flush (the sync point, or the next `spawn`, `despawn` or `insert`) in reservation order, so both executor modes give the same ids (ECS-26): `SpawnCommands` declares a write to a private `EntityAllocator` marker, so two spawning systems never share a wave, and `Commands` keeps insert, remove, despawn and push without declaring access. A panic inside a schedule restores every taken system body and run condition before it reaches the caller and drops what the panicking run buffered; finished systems' commands apply at the next sync point (ECS-26). Waves (ECS-32): `World::pack` places a system after the wave of each predecessor and of each earlier system it conflicts with, and a system that takes the whole world after every earlier system, so the modes run systems in the same order. Reflected components (ECS-07): `World::register_reflect::<T>()` registers a component that derives `Reflect` under its type path (ECS-22); `get_value` and `set_value` read and write it as a `Value` by name, a value of the wrong shape is refused with `EcsError::Reflect`, and snapshots carry it (its rows hold the reflection binary codec as hex). A world that registers nothing new snapshots exactly as before. `restore_ron_known` restores a RON snapshot but skips, and names, columns no registered component has, which a hot reload uses after a game drops a component type (SCRIPT-01); `snapshot_names` lists the names snapshots key columns by. `reflected_info(name)` gives a reflected component's `TypeInfo`, `value_changed(entity, name, since)` answers `changed` by name, and `register_reflect_resource::<R>()` with `resource_value(name)` and `reflected_resource_info(name)` reads resources by name (resources carry no change ticks), which UI bindings use (UI-07), and `World::map_reflected_snapshot` rewrites the reflected rows of a snapshot in place, which a plugin swap uses to migrate changed types (SCRIPT-02). Persistent identity (ECS-09, done): `EntityGuid(u64)`, immutable once inserted through a new `Component::MUTABLE` const (default `true`; `false` makes `get_mut`, `&mut T` queries and `map_parallel` fail to build for the type). `World::assign_guid` (or `insert`, or `set_value("EntityGuid")`) gives one and refuses a guid another live entity holds (`DuplicateGuid`), a different guid on an entity that has one (`GuidAlreadySet`; remove it first) and 0 (`ReservedGuid`); the same guid again is a no-op without a change tick. `World::guid_entity` reads a `BTreeMap` index kept by a crate-private component hook table (`check`, `on_insert`, `on_remove`, `reset`, keyed by `TypeId`) that `insert`, `remove`, `despawn` and the restore reset run, so callers never touch it. Only immutable components can be hooked, so `insert` and `remove` of a mutable component never read the table (the check is `!T::MUTABLE`, settled at compile time), and a despawn runs a remove hook only where the entity holds that component. Its text and reflected form is 16 lowercase hex digits (`Display`, `FromStr` and a hand-written `Reflect`), and every world reads and writes it by name without registering it. Snapshots carry it as a built-in first column, written only while a live entity holds a guid, so a world without guids snapshots byte-for-byte as before and the bytes never depend on when a guid arrived; a restore checks the column (duplicates, 0, malformed rows) before it changes anything. The `ecs_set` and `ecs_query` tools take such components through `ComponentType::reflect`. The `ecs_*` agent surface (ECS-15) lives in this crate behind its `tools` feature, over `euc_agent_surface` without `host`: `EcsSurface` reaches a session's `World` through the host's `SessionAccess` (MCP-15), and `ComponentType` names the component types it reads and writes as JSON. `euc_engine_mcp` only registers it with its sessions' component types; the tool names, schemas and versions are unchanged. Component storage is fixed the first time a type is stored or registered. `tests/headless.rs` runs 1,000 moving entities on a headless kernel `App` for 10,000 fixed ticks with no window, GPU or audio, despawning and respawning through deferred commands, and two runs from one seed give the same `blake3` hash of the binary snapshot.

**Done (ECS-11, done).** `World::component_id(name)` finds the id registered under a name, and `World::changed_since(id, since)` yields the live entities whose component was inserted or written after a change tick, walking archetypes in creation order and a sparse component's dense order, scanning each stamp column without a per-entity lookup and allocating nothing. `World::advance_change_tick` is public, so a reader that polls for changes takes its next `since` from it and sees every write exactly once. `changed`, `value_changed` and `changed_since` share one tick rule: a `since` at or after the current tick matches nothing, and one at least 2^31 change ticks behind matches every holder, so readers keep working once the change tick passes 2^32. `register_component` panics when a name or a type is registered a second time with a different partner; the same type under the same name stays idempotent. `World::component_id_of::<T>()` gives the id a type is registered under, whatever its name. Since ECS-22 a reflected type and its replicated binding share the path as their name, so `register_reflect` and `bind` run in either order.

**Built (names copied on registration, SCRIPT-15, done).** The world keeps its own heap copy of every component, reflected component, reflected resource and system name it is given (one per distinct text across the process), so the `&'static str` that `component_name`, `reflected_names`, `reflected_path`, `system_names`, `system_timings`, `conflicts` and `last_plan` return stays readable after a plugin library that registered the name is unloaded.

**Built (type info and system access copied on registration, SCRIPT-17, done).** `register_reflect` and `register_reflect_resource` keep `euc_reflect::detached` copies of the type's description, which `reflected_info` and `reflected_resource_info` return. A system's `reads` and `writes`, its anchors and its query access's type names are interned as its name is (one list per distinct list). `World::system_desc(name)` returns a system's description, those copies, so a tool can read what a system says it accesses.

**Built (the host's interners, SCRIPT-23, done).** `World::new` stores pointers to the interners of the `euc_ecs` that ran it (names, access lists, and `euc_reflect::detached` for type descriptions), and every registration path copies through the world's pointers rather than calling its own crate's statics. A plugin library compiled with its own copy of `euc_ecs` therefore copies into the host's sets when it registers into a host's world, so the copies are bounded by the distinct descriptions across library reloads. Only registration reads the pointers.

**Done (ECS-16, done).** `ChildOf` and `Children` upkeep runs on the hook table (`src/hierarchy.rs`), with no special case left in `insert` or `despawn`. Re-parenting and removing `ChildOf` unlink the old parent, so despawning that parent no longer despawns the child. The same parent again changes nothing (no store, no change tick). A dead, self or descendant parent is refused, so the hierarchy has no cycle. `Children` is immutable, sorted by entity index, present exactly when a parent has a child, and refused on a public insert or remove. Snapshots carry the hierarchy: a built-in `ChildOf` column, second after `EntityGuid`'s and written only while a live entity holds a `ChildOf`, so a world without one snapshots byte for byte as before (pinned). Every restore, `restore_ron_known` and a plugin swap included, checks the column first (parent alive, not itself, no cycle) and rebuilds `Children` through the hooks. MSNP stays version 1.

**Built (ECS-17, done).** Public component hooks. `Component` has `const HOOKED: bool = false` and four infallible hooks with empty defaults, `on_add`, `on_insert`, `on_replace` and `on_remove`, each given a `HookContext` (entity, `Option<ComponentId>`, the world read-only and `Commands`). Only a type with `HOOKED` set runs them, so others pay nothing; a hooked type joins the ECS-09 hook table when first stored and a despawn reaches it there. A new value runs `on_add` then `on_insert`; a replace `on_replace`, the store, `on_insert`; a remove `on_replace` then `on_remove` with the value still stored; a despawn runs every public type's `on_replace` and `on_remove`, in type-name order, before the engine's own hooks, entity first and then its cascade. Structural changes go through the hook's commands, which apply when the outermost `insert`, `remove` or `despawn` returns, so no hook runs inside another; a direct one does not build. In-place writes and snapshot restores run no public hooks, and a `RollbackSet` refuses a hooked type at compile time. Both executors give the same snapshot.

**Done (ECS-18, done).** Guid minting and derivation: `EntityGuid::RUNTIME_BIT` and `is_runtime`, `authored_from_bits` for tools, `derive` v1 (BLAKE3 `derive_key` with a public context, bit 63 cleared, 0 mapped to 1, pinned by eight golden vectors computed outside the implementation), and `GuidMinter`, a resource that mints `RUNTIME_BIT | minter_id << 40 | counter`, refuses to wrap, and resumes from a `GuidMinterState` its owner persists. The world still never mints, and the minter is not in world snapshots. The rules for minter ids, crashes and rewinds are under What to build item 20.

**Done (ECS-21, done).** World snapshots are a complete in-session state. `Entity` serializes and reflects as its canonical agent id (`"3v1"`) in every form: serde (RON and JSON), `Reflect` (`Value::Str`, `TypeInfo` name `"Entity"`) and the agent tools, and both decoders accept only the text `agent_id` writes, so `"+3v1"`, `"03v1"` and generation 0 are refused. So components holding `Entity`, `Option<Entity>` or `Vec<Entity>` register with `register_reflect` or `register_reflected` and round-trip through RON, MSNP and a plugin swap unchanged; a dead entity's id stays legal data. `WorldSnap` and `EntitySnap` carry the free list as an optional `free` field, written only when it is not the dead indices in ascending order (what a restore derives), so worlds that never needed it keep their bytes and MSNP stays version 1. Every restore checks it is a permutation of the dead indices before anything changes, then takes it, so after any restore `spawn`, `reserve_entity` and `EntityReserver` give the ids the live world would. A snapshot is the world as of the last flush; every restore refuses a target world with reservations pending. `euc_verify`'s `SimState` folds the free list into `(entities)`, so the determinism checker sees allocator order. A slot whose entity at generation `u32::MAX` is despawned is retired: it never joins the free list again, so no id is handed out twice; the free list is a permutation of the dead, unretired indices, and a restore derives and checks it that way (ECS-27, done).

**Done (ECS-19, done).** Removal records by component id: `World::track_removals`, `removed_since`, `removals_since` (`Removal { entity, component }`) and `has_component`, over one bounded ring per world (`WorldDesc::removal_log_capacity`, default 65,536 records), with `EcsError::RemovalsLost` and `RemovalsUntracked`; `EcsError` is `#[non_exhaustive]`. The rules are under Change detection. A world that tracks nothing pays one branch per remove and despawn, and recording allocates nothing (a differential allocation test). `bench_despawn_tracked` has its budget row.

**Done (ECS-22, done).** One canonical name per reflected component: its `TypeInfo::path` (`module_path!()::Ident`, or a `#[reflect(path = "...")]` pin). `register_reflect` and `register_reflect_resource` register under the path, and the snapshot column is keyed by it; replication's `bind` registers under `Replicated::NAME`, the same path, so either order gives one id and one name, and two modules' `Health` live in one world. `get_value`, `value_changed`, `reflected_info`, `resource_value` and `reflected_resource_info` return `Result` and, with `set_value`, `reflected_path` and `reflected_resource_path`, accept the path or a short name only one reflected type has: an ambiguous one is `EcsError::AmbiguousName` naming the sorted paths, an unknown one `UnknownComponent` or `UnknownResource`, and no lookup answers "absent" for a wrong name. `remove_value` removes a reflected component by the same names and returns the value it held, through the typed `remove`, so hooks and removal records see it (ECS-28, done). The reserved names `EntityGuid` and `ChildOf` are checked on the short name. `restore_ron` (and so `restore_binary`) checks every column against the codecs before changing anything, and refuses a short-keyed snapshot naming the path it should have; `restore_ron_known` still skips and names unknown columns. `ComponentType::reflect` names a type by its path, and the `ecs_*` tools accept a unique short name as an alias (`ComponentType::find`); `catalogue.json` is unchanged.

**Built (GAME-83, review).** `World::value_reader` finds a reflected component by name once and reads it from many entities. `get_value`, which is built on it, looks through every registered type each time.

**Done (ECS-10, done).** Rollback column snapshots: `RollbackSet::builder().with::<T>()` (a `Copy`, mutable component; an immutable one fails to build), an optional `scope::<M>()` marker, and `bind(&World)`, which resolves each type's `ComponentId`, refuses an unregistered type or two scopes, and orders the set by `ComponentId`. `World::capture_columns` and `capture_columns_into` copy the set's values on the live entities holding the marker (or every live entity) into a `ColumnSnapshot`, typed and with no `Value`, serde or new `unsafe`; `capture_columns_into` reuses a snapshot's buffers, so a prediction ring allocates nothing in steady state, and a scoped capture costs time and memory in proportion to what it captures (`ColumnSnapshot::memory_bytes`), as does a scoped restore. `World::restore_columns` puts the values back on the captured entities still alive with the captured generation and changes nothing else: no spawn, despawn or revive, and no change to the allocator, the hierarchy, the guid index, components outside the set or entities outside the capture. It returns `ColumnRestore { restored, dead }`, refuses another world's or an unfilled snapshot before any change, and runs with reservations pending. Its writes are changes, its removals are recorded, and a value-only restore allocates nothing. `snapshot_column` and `restore_column` stay for RON tools. `ColumnSnapshot::rebind(from, to)` (NETC-16, done) moves one captured entity's values to another without allocating, so a restore writes them to `to` and skips `from` (in an unscoped snapshot `from` stays alive but uncaptured, and a restore leaves it alone); netcode uses it to give an adopted spawn its copy's history. Whole-world rollback is ECS-23.

**Built (ECS-23, done).** Whole-world rollback for a world that holds only the deterministic simulation. `WorldRollbackSet::builder()` lists the component types (`with::<T: Clone>()`; `EntityGuid`, `ChildOf` and `Children` always), resources (`resource::<R: Clone>()`) and events (`event::<E: Clone>()`) that are simulation state, and `bind(&World)` refuses an unregistered type. `World::capture_world` and `capture_world_into` copy the allocator (generations, alive bits, the free list in its order), every archetype in creation order with its rows in order and their added ticks, every sparse set in dense order, the archetype edges, the guid index, and the listed resources and both queues of the listed events, through `clone_from` into a reused `WorldSnapshot`, so a ring allocates nothing in steady state; a capture refuses a world whose live entities hold a component type the set does not list. `World::restore_world` checks first (this world's filled snapshot, no reservations or deferred operations pending) and then cannot fail: it gives back that layout exactly, dropping archetypes made after the capture, so a world that rolled back and re-simulated iterates, checksums and hands out ids as one that never mispredicted. It rebuilds the guid index through the hook table's `reset` when it differs, runs no hook, marks every restored row changed and keeps its added tick, clears the removal log, and returns `WorldRestore { allocator_changed, archetypes_dropped }`. `World::timeline()` is bumped by every restore that changes the allocator (this one and the RON and binary restores), so holders of cached `Entity` values know to drop them; module rule 3 holds within one timeline. Resources and events the set does not list, and `GuidMinter`, are not restored. `bench_world_rollback_8` (one restore and eight ticks with captures, on a 2,000-entity P1-scale fixture) measured 0.31 ms and `bench_world_capture_p1` 0.008 ms on a cloud container. `RollbackSession` itself is NETC-09.

**Done (systems between two anchors, NETC-13, done).** `World::add_system_between(after, before, desc, system)` orders a system after one system and before another; `ordered` now keeps both edges. Netcode's server runs its prediction systems between physics' `sync_in` and `step`, and between `step` and `sync_out`.

**Done (restore decodes first, ECS-31, done).** A restore decodes every row before it changes the world, so a damaged snapshot leaves the world as it was.

**Done (chunk tests under Miri, ECS-29, done).** The ECS chunk tests, the only `unsafe` under the ECS, run under Miri, and a change to the chunk storage requires them.

**Built (events read in place, BEH-20, done).** `World::events::<T>()` iterates last run's events of a type by reference, in the order they were sent, without copying them out as `read_events` does; perception reads its `Stimulus` events through it, so a warm perceive allocates nothing. The server's melee judging reads a swing's `ShotImpact`s, anti-cheat's visibility gather its `GameplayLoudness` events and its line-of-sight validator its `HitResolved` rows through it too (ECS-34, done), so none copies a tick's events.

**Built (a warm run's own allocations, ECS-33, done).** A schedule's order and waves are planned once per label and executor mode and kept until a system is added (`schedule_version`; a system's kind is recorded when it is pushed), so a run no longer replans: `bench_schedule_500_systems` went from 2.6 to 3.2 µs a system to about 0.35 µs on a cloud container. A run's lists are kept in the world and reused, each wave call is prepared just before it is spawned, and a function system's `Query` iterates its claim in place (`QueryIter` carries the claim's lifetime), so iteration allocates nothing. A warm run makes `2 + 3·n` allocations in one parallel wave and `5·n` one system at a time, pinned in `tests/wave_alloc.rs`; ECS-35 removes them.

**Built (a warm run allocates nothing, ECS-35, done).** A warm schedule run makes 0 allocations, in a parallel wave on every pool mode and with no pool, and one system at a time; `tests/wave_alloc.rs` pins 0, with `boxed_spawns` 0. With no `unsafe`: each query keeps its matched archetypes and the positions of the columns its claim takes in its `QueryState`, extended as archetypes are matched, so a claim never scans a table; the pool's lists live in the world, each query's claim lists and sparse `&mut T` slot buffers in its state, and each system's prepared run in lists it owns, all kept empty between runs and reused through an in-place `collect` of an empty `Vec` (a std implementation detail, commented beside `recycle`; the pinned counts notice if it stops holding). A run is two steps: `SystemParam::claim` takes the run's columns and resources from the wave's pool into a `Prepared` on the scheduling thread, and `SystemParam::fetch` builds the parameter from it on the system's job, so the job captures only the wave slot (which holds the system) and its prepared run's place, inline, with `spawn_inline`'s compile-time check, and nothing is boxed. This changes the public `SystemParam` trait (`fetch` takes a `Prepared`, `claim` is new). A system's query iteration now allocates nothing on any thread, even the first time a worker runs it (`tests/param_iter_alloc.rs`).

**Built (system sets and the schedule report, ECS-12a, done).** Planning moved to `src/schedule.rs`. `SystemSet` is a named label (`SystemSet::new(&'static str)`, the name copied through the world's interner like system names), `OrderTarget` names a system or a set, and a system has any number of anchors and sets: `System::in_set`, `before_set` and `after_set`, and `before` and `after` now add an anchor rather than replace the one anchor. `World::configure_set(label, set)` returns a `SetConfig` with `before`, `after` and `in_set`; `World::add_to_set(label, name, set)` puts a system of either kind in a set by name, resolved at plan time; `World::allow_ambiguity(a, b)` silences a pair. Each is a schedule change that moves `schedule_version` on, so a cached plan (ECS-33) never outlives it. The graph has one node per system and a start and an end node per set; Kahn's algorithm runs over it with a binary heap keyed by insertion index (a set's nodes by the system count when the set first appeared), so planning is `O((V + E) log V)` and a schedule with no sets plans exactly the old order (`tests/sets.rs` and `euc_gameplay/tests/schedule_order.rs` compare it with a copy of the old planner on random anchors, the headless fixture and the gameplay world). The wave rule (ECS-32) reads the new edges, a set's nodes passing on the latest wave before them. `World::schedule_report(label)` returns a `ScheduleReport`: `ambiguities` (conflicting pairs with no path either way, found from an index of readers and writers per accessed name and one reachability bitset row per node, so only conflicting pairs are examined), `unresolved` (anchors naming no system, or a set with no members and no configuration, and `add_to_set` naming no system) and `cycles` (the strongly connected components Kahn's algorithm leaves, by name; their systems still run after the rest, in insertion order). A run never computes the report. `World::planned_order(label)` gives a schedule's order without running it. `system_graph_json` (and `ecs_schedule`) gains each system's `sets` and the report's `ambiguities`, `unresolved` and `cycles`; `system_graph_dot` draws sets as clusters.

**Done (ambiguities and cycles refused in Deterministic mode, ECS-12e, done).** Planning a schedule for a Deterministic run checks its graph once a plan (the plan cache keeps the answer until the schedule changes, so a warm run checks nothing): an order cycle panics with `EcsError::OrderCycle { schedule, cycles }`, else an unallowed ambiguity with `EcsError::Ambiguous { schedule, pairs }`, each message naming every cycle or pair and what the pair shares. `World::check_schedule(label)` returns the same error without running. A Parallel run still runs and only reports. `World::chain(label, &[names])` orders systems already added by name, each after the one before it that names a system at plan time; a name that names nothing is skipped, so a plugin can name an optional neighbour, and edges that agree with the planned order never change it. The engine's worlds had 729 distinct ambiguous pairs across its tests, 293 of them run in opposite orders in different worlds because plugin install order decided (a server ran checkpoints, respawn and weapons before the physics step, an offline world after it), so no pin could keep every world's order: the gameplay, combat, weapons, bots, behaviour, networked gameplay and networked animation plugins now pin one tick order, written in `euc_gameplay`'s plugin doc (perception, squads and brains after the step; bots steer from the last tick's decisions). No determinism golden or test expectation moved: the first order tried moved one (`euc_behavior`'s perception budget digest, from brains deciding before perception), and the order was changed to keep it. Tests in `tests/strict.rs` and `euc_gameplay_net/tests/schedule_check.rs` (`engine_worlds_have_no_ambiguity`).

**Done (run one set, ECS-12b, done).** `World::run_set(label, set)` runs only the members of `set` (systems put in it or in a set nested in it, at any depth) at the world's executor mode, with one sync point at the end. It does not advance the change tick, even for `Tick` (re-simulation owns the tick), and events flip as after a full run. The restricted plan is the full run's order filtered to the members and packed by the same wave rule, a left-out system passing its order on as a set's node does, so there is no second ordering path and a member never runs before one it follows in a full run. The plan cache keys on `(label, mode, set)`, so a warm `run_set` allocates nothing (`tests/wave_alloc.rs`). A set the schedule never named runs nothing and still syncs. `last_plan` shows the restricted plan after a `run_set`. Netcode's `PredictionSystems` list is not moved yet.
**Built (claims given back to the pool, ECS-12c, done).** A run's parameters borrow their claim instead of taking it: each column, sparse set and resource of a run's pool sits behind its own `std::sync::RwLock`, `SystemParam::claim` records which parts a system takes and how (read, write, or the ticks alone) and holds them in the pool's per-part count on the scheduling thread, and `SystemParam::fetch` builds the parameter on the system's job from leases (the lock guards) that end with the run. `Pool::give_back` releases a finished run's counts: a written part is free again, and a read part is free for a writer once its last reader has given it back, so a later system that conflicts with it can claim the same parts from the same pool (what the ready-queue executor, ECS-12d, needs). The counts are what keep claims disjoint and give the existing panics at claim time, so no lock is ever contended. Still no `unsafe`, and a warm run still allocates nothing (`tests/wave_alloc.rs`, `tests/param_iter_alloc.rs` pin 0). `SystemParam::fetch` now takes a `Fetching` cursor over the run's claim and leases and returns `Item<'s, 's>`; `claim` no longer takes a `RunInfo`. Waves still end before the next starts, so nothing schedules differently yet.

**Done (the ready-queue executor, ECS-12d, done).** `ExecutorMode::Parallel` runs a function system as soon as every system it must follow has finished: its ordering predecessors and the earlier systems it conflicts with, as edges the plan holds per segment (`src/executor.rs`). Systems that take the whole world split the order into segments and run alone between them. Each segment runs on one scope: a job takes its system out of a shared state under a `std::sync::Mutex`, runs it unlocked, then under the lock gives its claim back (ECS-12c), claims the parameters of each successor that reaches zero in schedule order and queues it; one thread at a time spawns the queue with no lock held, so a pool that runs jobs inline neither deadlocks nor recurses per system. `System::priority(TaskPriority)` sets a system's job priority. Ticks are fixed in schedule order before a segment starts and the sync point applies in schedule order, so the world matches Deterministic mode at any worker count and finish order (`tests/ready.rs`: a generated 200-system schedule with random access, anchors and entity reservations, at 1, 2 and 8 workers and shuffle seeds 1 to 8). No `unsafe`, and a warm run still allocates nothing on every pool mode (`tests/wave_alloc.rs` unchanged). Waves stay planned, as `last_plan`'s view.

**Built (cosmetic components, ECS-24, done).** `World::register_reflected_cosmetic` and `register_reflect_cosmetic` register a component as presentation state: it stays in `snapshot_ron` (and the binary snapshot built from it), so hot reload and agent sessions restore it and agents read it, and it is left out of `World::state_view_ron`, the snapshot without cosmetic columns. `World::state_hash` (FNV-1a 64 over that view) is the one state hash: engine-mcp's session hashes (`session_snapshot`, call logs, replays) and `euc_verify_harness::state_hash` call it, and `euc_verify`'s determinism checker reads the same view, so a frame time a cosmetic component holds can never show as divergence. A world without cosmetic components gives its snapshot's text and the hash sessions gave before, so recorded hashes stay valid. `is_cosmetic` and `cosmetic_names` list them. First users: `euc_gameplay`'s `CameraRig` and `CameraView` (GAME-24's N5): a world presenting under `Frame` now hashes the same as one on `Tick`. Tests: `tests/cosmetic.rs` (a round trip through a snapshot; worlds differing only in cosmetic components hash the same; a sim difference still diverges; without cosmetic components the view is the snapshot), `euc_gameplay/tests/present.rs`, `euc_verify`'s `an_ecs_run_leaves_cosmetic_components_out`.

**Built (ECS-13).** Typed relations (`src/relation.rs`, ruling `reviews/ecs13-ruling.md`). A kind is a marker type implementing `RelationKind` (`NAME`, unique per world, and `ON_DESPAWN: DespawnPolicy`, one of `Cascade`, `Orphan`, `Forbid`). `Relation<R>` (`new(target)`, `target()`) is the source's component, one target per kind, retargeted with `insert` and dropped with `remove`; `Related<R>` (`sources()`) is the target's, the reverse index, kept by the engine in place, sorted by entity index and present exactly while the target has a source. Both are immutable, and a public insert or remove of `Related<R>` is refused (`EngineMaintained`). A kind joins the hook table at its first store or `World::register_relation` with two entries, after the engine's three and in `NAME` byte order; `insert` and `remove` learn of it through a `#[doc(hidden)]` `Component` item read only for immutable types, so other types pay nothing. A dead target is refused (`Dead`), the source itself too (`RelationToSelf`), the same target again changes nothing, and longer cycles are allowed; a `NAME` another kind in the world uses, `EntityGuid` or `ChildOf` panics. Reads: `World::target`, `sources`, and across kinds `relations_of` and `relations_to`, the hierarchy first as kind `"ChildOf"`, then the kinds in `NAME` order, none allocating; wildcard queries are ordinary queries over `Relation<R>` and `Related<R>`. Despawn applies each kind's policy to the sources of every entity it removes, in the order under Entity lifecycle; `Forbid` refuses with `DespawnForbidden { relation, target, source_entity }`, nothing changed, and the walk runs only while a `Forbid` kind is hooked. Commands relate entities reserved in the same system; a refused deferred operation is dropped. `WorldRollbackSetBuilder::relation::<R>()` puts both types in a whole-world rollback set without registering them, and a restore copies them exactly. `ChildOf` and `Children` are unchanged. `tests/relations.rs`, `tests/relations_alloc.rs` (a warm retarget and the reads allocate nothing), and the `bench_relation_link` and `bench_relation_cascade_despawn` rows.

**Built (archetype moves and despawns cost less, ECS-45, review).** A move takes each value from column to column with no box, and each table remembers where adding or removing a type leads, so `bench_archetype_move` went from about 140 to 54 ns on a cloud container. A despawn skips the hook walk for a table with no hooked type, and the removal log is a ring of three arrays (18 bytes a record), all written when tracking starts. `remove` drops the removed value after the entities' locations are right, so a panicking `Drop` leaves every other row whole; `despawn` does not yet. No `unsafe`.

**Built (relations in world snapshots, ECS-43, review).** `snapshot_ron`, `MSNP`, the state view and the state hash carry relations: one built-in column per kind, named `R::NAME`, after `EntityGuid`'s and `ChildOf`'s and before the components', in `NAME` order, written only while a live entity relates through the kind, so a world without relations snapshots byte for byte as before (pinned) and `MSNP` stays version 1. Rows are the target's bits in 16 hex digits, as `ChildOf`'s are, and the schema hash covers the columns. Every restore checks them before it changes the world (target alive, not the source itself) and stores them through the hooks, which rebuild `Related<R>`. The world restored into must know the kind: a game or plugin calls `World::register_relation` where it registers its components. `restore_ron` refuses an unknown kind; `restore_ron_known`, and so a plugin swap, skips and names it. A kind and a component cannot have one column name: the second registration panics.

**Built (bundles in one archetype move, ECS-41, review).** `World::insert_bundle`, `Commands::insert_bundle` and `SpawnCommands::spawn_bundle` take a `Bundle`, a tuple of 1 to 12 components, and leave the world the single inserts in that order would: hooks, change ticks, relations, removal records, command order, tables and edges. Neighbouring table components without hooks are stored in one move; sparse and hooked ones, `ChildOf`, `EntityGuid` and relations are stored one by one at their place. At a refusal `World::insert_bundle` stops, and the commands drop that component and go on. Replaced values are dropped once their run is stored. `bench_spawn_batch` went from about 36 to 13 to 16 ms on a busy cloud container, still past its 6 ms limit. No `unsafe`.

**Built (batched spawn, ECS-46, review).** `SpawnCommands::spawn_batch` takes many bundles of one type in one command and leaves the world `spawn_bundle` for each would, ids, ticks and tables included. Where the bundle has no hook, sparse component or relation, the plan is looked up once and each column grows once. `bench_spawn_batch` uses it: 7.3 to 7.4 ms for 100k entities of five components on a cloud container, against 14.8 to 15.7 ms one by one (`bench_spawn_bundles`), still past the 6 ms limit there. No `unsafe`.

**Still to do.** A source has one target per kind (ECS-44). Component hooks from a derive (`euc_ecs_macros` is not built, so a type sets `HOOKED` by hand); `ecs.removal_log_capacity` is not live: worlds take it through `WorldDesc`, and nothing builds worlds from a game's resolved settings yet; generations wrap after 2^32 reuses of one slot (`wrapping_add(1).max(1)` reuses generation 1), which breaks "never reused with the same generation" for a slot reused at a high rate over long uptime; the pass that clamps very old change stamps (Change detection) is not built, so a stamp untouched for more than 2^31 change ticks can wrap and be reported as changed; `ComponentId` is per world (registration order), not process-wide as the Multiple worlds paragraph says, so consumers resolve ids per world by name; the cook-time guid uniqueness check (world cook). The binary snapshot is uncompressed; zstd is now decided (IO-05) and reachable through `euc_compress` if snapshots need it. The benchmarks (ECS-08) are in `tests/bench.rs` rather than `benches/`: the nightly perf gate runs the ignored `bench_*` tests in release and judges them against `verify/baselines/`, and their fixtures (1M simple entities, characters, high churn) run at 10,000 entities in `cargo test`. They have not run on the console-baseline machine. On a cloud container, iteration, spawn and snapshot are well past their hard limits. After ECS-30 (done), 1M-entity iteration takes about 9 ms against 0.6 ms, where a plain slice loop takes 1.4 ms on the same machine. Spawning 100k as bundles takes about 13 to 16 ms against 6 ms (126 ms before ECS-45, 36 ms one insert at a time); 100k boxed commands writing the same values into plain `Vec`s take 8 to 11 ms there (ECS-41, review). Despawning 100k takes about 3.7 ms, at its 4 ms limit, and about 5 ms with every component tracked, past it (ECS-45, review). A 100k snapshot takes about 210 ms against 8 ms, because the snapshot is RON. The fixes still to come are filed as ECS-40 and ECS-42; the limits stay absolute for the reference machine (ECS-30's delegated ruling, 2026-12-19), and the iteration rows' reference-machine run is VER-20's. `bench_change_ticks` is not measured, because there is no untracked mutable path to compare with, and parallel iteration is measured as 14 systems in one wave, because queries have no parallel iterator yet. Miri is not published for toolchain 1.99.0, so it was not run.

## Purpose and scope

The ECS is the runtime data model of Eucalyptus. All game state (characters, vehicles, props,
lights, network proxies, NPC brains) lives as **entities** made of plain-data **components**,
transformed by **systems** that the scheduler runs in parallel on kernel jobs. It is the
backbone that lets the engine use every core every tick and lets agents reason about state
through one uniform, reflectable model.

**In scope**

- Entity allocation with generational IDs; archetype (table) storage plus optional sparse-set storage for churn-heavy components.
- `EntityGuid(u64)`: the persistent entity identity for placed entities, source files, saves and patch logs. `Entity` handles are per-session and never persisted.
- Components, resources (singletons), events, commands (deferred structural changes).
- Queries with filters, change detection, parallel iteration.
- Systems, system sets, schedules with automatic conflict detection and parallel execution.
- Entity relations (parent/child hierarchy and typed relations) and transform propagation hooks.
- Multiple worlds per process, world snapshots and serialisation hooks.
- Deterministic execution mode.
- Debug, profiling and agent surface for inspecting and editing live worlds.

**Out of scope (owned elsewhere)**

- Thread pool and job primitives: [runtime-kernel](runtime-kernel.md).
- Type metadata and serialisation formats: [reflection](reflection.md).
- Network replication of components: [replication](../networking/replication.md).
- Prediction rollback buffers: [prediction-lag-compensation](../networking/prediction-lag-compensation.md).
- Spatial indexing (what is near X): [world-partition](../world/world-partition.md) and [physics](../simulation/physics.md).
- Prefab and level-instance authoring: world-editor (studio), [world-partition](../world/world-partition.md).
- Undo/redo transactions: editor-shell (studio) (built on ECS change tracking plus `euc_reflect` patches).

## What to build

1. **Entity allocator**: `Entity` = 32-bit index + 32-bit generation; free-list reuse; reserve IDs from any thread lock-free (atomic cursor) so commands can create entities in parallel.
2. **Component registry**: assigns a dense `ComponentId` per type at registration; stores layout, drop fn, storage kind (table or sparse), and the `euc_reflect` `TypeInfo` handle. A reflected type is registered under its `TypeInfo::path`, its one stable name for the world, snapshots, tools and replication; lookups also take its short name while no other reflected type has it, and refuse an ambiguous one naming the candidates (ECS-22). `register_component`, `register_reflected` and `component_id` take exact explicit names.
3. **Archetype table storage**: one table per unique component set, struct-of-arrays columns, 16 KB chunked columns aligned to 64 bytes; archetype graph edges cache add/remove transitions.
4. **Sparse-set storage**: for tags and components added/removed every tick (e.g. `Stunned`, `InCover`), avoiding archetype moves.
5. **Resources**: typed singletons in the world (e.g. `TickClock`, `PhysicsWorld` handle), with `Res<T>` / `ResMut<T>` access.
6. **Change detection**: per-component-column `added` and `changed` ticks; `Added<T>`, `Changed<T>` filters; wraparound-safe 32-bit tick comparison.
7. **Query engine**: compile-time typed queries (`Query<(&A, &mut B), With<C>>`) with cached archetype matching, chunk iteration, `par_iter` that splits by chunk into kernel jobs.
8. **Commands**: per-job command buffers for spawn/despawn/insert/remove, applied at sync points in deterministic order.
9. **Events**: double-buffered `Events<T>` channels with readers tracking their cursor; events live two ticks unless consumed by a persistent reader.
10. **Systems**: plain functions whose parameters declare access (`Query`, `Res`, `ResMut`, `Commands`, `EventReader`, `EventWriter`, `Local`); conversion via `IntoSystem`.
11. **Scheduler**: builds a DAG per `Schedule` from declared access and explicit ordering (`before`, `after`, sets); runs non-conflicting systems in parallel; inserts command sync points; supports run conditions and fixed-timestep schedules.
12. **Standard schedules**: `Startup`, `PreTick`, `Tick` (fixed), `PostTick`, `Extract` (copy to render/audio/UI), `Frame` (variable), `Shutdown`.
13. **Relations and hierarchy**: `ChildOf(Entity)` relation with maintained `Children` component, typed relations (`Relation<R>`), cascading despawn rules.
14. **Multiple worlds**: independent `World` instances (client, server, editor, preview) with a `WorldId`; cross-world entity mapping helper for PIE and listen servers.
15. **Snapshots**: RON and `MSNP` capture/restore of chosen components via reflection, fast binary path for tests, replays and editor PIE. Rollback column snapshots (`RollbackSet`, `ColumnSnapshot`, ECS-10) restore values only, on the captured entities still alive. Whole-world rollback (`WorldRollbackSet`, `WorldSnapshot`, ECS-23) restores the whole simulation world exactly, its table layout and row order included, for `RollbackSession`. A world snapshot restores entity ids exactly, so an `Entity` inside it is never remapped. Persistent formats (saves, level sources, prefabs) map entity references through `EntityGuid` at their own boundary (ECS-21). A snapshot also carries the free list when it is not ascending. The built-in `ChildOf` column keeps its rows as 16 hex digits of the parent's bits, and each relation kind has such a column of its targets (ECS-43); components holding `Entity` use its agent id.
16. **Deterministic mode**: stable system order, stable entity iteration order, no work stealing across order-sensitive boundaries, seeded RNG resources.
17. **Diagnostics**: per-system timing spans, archetype/entity counts metrics, system graph export (DOT/JSON), conflict explanations.
18. **Agent surface**: query entities, read/write components through reflection, spawn from templates, step schedules, dump the system graph.
19. **Benchmarks and test fixtures**: standard synthetic worlds (1M simple entities, 100k complex characters, high-churn) used by perf gates.
20. **`EntityGuid`**: a reflected `EntityGuid(u64)` component, assigned once when an entity is placed or first saved and never reused. A per-world index maps `EntityGuid → Entity` for loaded entities. [world-partition](../world/world-partition.md) persists it in cell source files and patch logs, world-editor (studio) uses it for picking and selection, and saves reference it. Uniqueness inside a world is checked at cook time.

    > **Resolution (delegated review, 2026-10-29).** `EntityGuid` is immutable once inserted. Identity changes only by remove and then assign, and a different guid on an entity that already has one is refused. `EntityGuid(0)` is reserved. Bit 63 set marks a runtime-minted guid: deterministic, from a persisted minter, never random (ECS-18). Bit 63 clear covers authored guids (random, minted by tools) and derived instance guids (`EntityGuid::derive`, ECS-18). The world never mints and never renumbers. A duplicate is refused and the caller decides: a cell activation skips the authored copy, instancing derives, a paste mints fresh, a restore refuses before it changes anything. Snapshots carry `EntityGuid` as a built-in first column, present exactly when a live entity holds one, so snapshot bytes depend on state and not on history. Replication never sends guids per tick. For level-placed entities they are the cook-time key that `NetEntity::stable` is derived from.
    >
    > **Resolution (delegated review, 2026-11-06).** Minting and derivation (ECS-18). A guid's 64 bits hold three namespaces. Authored guids (tools, from OS entropy through `EntityGuid::authored_from_bits`) and derived guids (`EntityGuid::derive`) keep bit 63 clear; runtime guids from `GuidMinter` set it (`RUNTIME_BIT`), so they never collide. Runtime layout: `RUNTIME_BIT | minter_id << 40 | counter`, a 23-bit minter id and a 40-bit counter that refuses to wrap (`GuidMinterExhausted`). `derive` v1, frozen forever: `blake3::derive_key("eucalyptus 2026 euc_ecs EntityGuid::derive v1", instance LE ‖ local LE)`, the first 8 bytes as a little-endian `u64`, bit 63 cleared, 0 mapped to 1; not commutative, nested as `derive(derive(outer, inner_instance), local)`, and not a security primitive. Minter id 0 is a save lineage's local authority, owned and persisted by the save; ids `1..=2²³−1` are assigned by online services, unique across the title, to a durable owner, and never re-issued. A save writes `GuidMinter::state()` atomically with its entities; a service persists a reserved high-water mark before minting into it and resumes there after a crash. A rewind may restore a `state()` taken beside the snapshot only while nothing minted after it has escaped. Clients never mint, and the world never mints. See `reviews/ecs18-expansion-review.md`.

## How it works

### Storage model

An **archetype** is the sorted set of `ComponentId`s an entity has. Each archetype owns a
**table**: one column per table-stored component, laid out struct-of-arrays, plus an `entities`
column. Rows are densely packed; removal is swap-remove (the moved entity's location is updated).

```text
Entity location index (by Entity.index)
  [ (archetype 7, row 0), (archetype 7, row 1), (archetype 3, row 0), ... ]

Archetype 7 = {Transform, Velocity, Health}
  chunk 0 (16 KB per column):
    entities : [e0, e1, e2, ... e511]
    Transform: [T0, T1, T2, ... ]      <- 64-byte aligned, contiguous
    Velocity : [V0, V1, V2, ... ]
    Health   : [H0, H1, H2, ... ]
    added/changed ticks per column per row
  chunk 1 ...

Sparse sets (for churny tags/components)
  Stunned: dense [e5, e9]  sparse[index] -> dense slot
```

- **Chunked columns**: fixed 16 KB chunks keep parallel splits cache-aligned and let column
  growth avoid huge reallocations. The chunk is also the unit of parallel work.
- **Archetype graph**: each archetype caches `add(C) -> archetype` and `remove(C) -> archetype`
  edges, so structural changes are an O(1) lookup plus a row move.
- **Sparse storage** is opt-in per component (`#[component(storage = "sparse")]`). Queries over
  sparse components iterate the smaller set and look up tables, so they are slower for bulk work
  but free of archetype moves.

### Entity lifecycle

1. `SpawnCommands::spawn` reserves an `Entity` atomically (no world lock) and records the bundle. A system that spawns takes `SpawnCommands`, which declares a write to a private entity-allocator marker, so two spawning systems never share a wave and every executor mode hands out the same ids in schedule order (ECS-26). Plain `Commands` (insert, remove, despawn, push) declares no access and never serializes systems. Ids follow the order reservations are made in, so a deterministic world reserves from one thread per system: a system that hands `World::entity_reserver` to several jobs of its own gets ids in their finish order.
2. At the next sync point, the command buffer is applied: find/create the archetype, push a row,
   write the location index, set `added` ticks.
3. `despawn` swap-removes the row, increments the generation, pushes the index to the free list.
   Stale `Entity` handles fail `world.get()` because the generation no longer matches.
4. A despawn applies each relation kind's `ON_DESPAWN` to the sources of every entity it removes, in the same call (so a deferred despawn, in the same sync point): `Cascade` despawns each live source, `Orphan` removes its `Relation<R>` (a recorded removal), and `Forbid` refuses the whole despawn, the world unchanged, while a live source outside the set the despawn removes (the entity, its `Children` subtree and `Cascade` sources, recursively) relates into it. Order, per entity: public hooks; the engine's remove hooks (relation kinds in `NAME` order); removal records; mark dead; then, depth-first, `Children` in index order, then each kind in `NAME` byte order with its sources in index order; then its storage. A dead entity is never revisited, so mutual `Cascade` ends, and the order does not depend on which kind a world met first, so equal worlds get equal free lists and next ids (ECS-13).
5. World snapshots keep entity ids exactly and never remap: an `Entity` inside a component is stored as its canonical agent id, and the free list's order travels with the snapshot, so a restored world hands out the ids the live one would (ECS-21). A snapshot is the world as of the last flush. Persistent formats (saves, level source files, prefabs, clipboard) are not world snapshots: they map `Entity` to `EntityGuid` at their own boundary by finding `"Entity"` values through reflection, and each decides in its own WP what a reference to an entity without a guid does. Replication maps to `NetEntity` in its codec. Container `TypeInfo` (`Option<T>`, `Vec<T>`) does not expose its element type yet, so such a walker cannot find an `Entity` inside one from `TypeInfo` alone.

### Queries

A query type such as `Query<(&Transform, &mut Velocity), (With<Player>, Without<Dead>)>` is turned
into an `Access` descriptor (reads: Transform; writes: Velocity; filters: Player, !Dead) at system
registration. The query keeps a cache of matching archetype IDs, updated incrementally when new
archetypes appear (archetype generation counter), so iteration never re-scans all archetypes.

`par_iter` splits matching chunks into kernel jobs (`Scope::for_each_chunk`), with a minimum batch
size tuned per query (default 1,024 rows) to avoid job overhead on small sets.

### Change detection

Every column stores `added_tick` and `changed_tick` per row (u32). The world has a
monotonically increasing `change_tick` incremented per system run. A system remembers the tick it
last ran at; `Changed<T>` matches rows whose `changed_tick` is newer. `&mut T` access returns a
`Mut<T>` guard that sets `changed_tick` on first deref-mut, so read-only paths through mutable
queries do not mark changes. Ticks are compared with wrapping arithmetic; a maintenance pass
clamps very old ticks every 2^30 ticks to avoid false positives after wraparound.

This feeds replication (send only changed replicated components), render extraction (upload only
changed instances to the GPU scene), and editor live views.

**Removal records (ECS-19).** A removal leaves no row to stamp, so a reader that knows components
only by `ComponentId` reads removals from a log instead. Tracking is opt-in per component
(`World::track_removals`, at bind time), and the log is one bounded ring per world, shared by every
tracked component (`ecs.removal_log_capacity` records of 18 bytes, through
`WorldDesc::removal_log_capacity`). A record is written after the component's remove hook and
before its storage is dropped, by `remove` (only when the entity held it) and by `despawn`, which
records every tracked component the entity holds in ascending `ComponentId`, before the entity is
marked dead and before the cascade, so a cascade is pre-order and a removal a hook triggers (a
parent's `Children`) comes first. An `insert` over a value, re-parenting included, is not a removal.
Stamps are full `u64` change ticks compared exactly (`stamp > since`); ECS-11's 2^31 window does not
apply. `removed_since(id, since)` and `removals_since(since)` share the reader loop's `last` with
`changed_since`, and presence (`World::has_component`) settles a remove followed by a re-insert.
Nothing is lost silently: an untracked id is `RemovalsUntracked`, and a `since` older than the
overflow horizon, a whole-world restore (which clears the log) or the component's tracking start is
`RemovalsLost`, after which the reader resyncs from the world and continues with its `now`.

A column restore (`restore_columns`, ECS-10) is a write like any other: its in-place writes and
inserts are changes, its removals are recorded, and it does not clear the log.

### Scheduling

```mermaid
flowchart LR
    A[Systems registered with access + ordering] --> B[Build DAG per schedule]
    B --> C{Conflicts?}
    C -->|read/write overlap, no explicit order| D[Ambiguity report<br/>error in deterministic mode]
    C -->|ok| E[Topological levels + command sync points]
    E --> F[Executor: ready systems -> kernel jobs]
    F --> G[Apply command buffers at sync points]
    G --> F
```

- Two systems **conflict** if one writes a component/resource the other reads or writes (with
  archetype-level refinement: `Without` filters can prove disjointness).
- The executor keeps a ready queue: a system becomes ready when all its dependencies have finished
  and no running system conflicts with it. Ready systems are submitted as kernel jobs with the
  system's `TaskPriority` (input and netcode systems are `Critical`).
- Command buffers are per worker thread; at a sync point they are applied in **system order, then
  submission order**, which is deterministic even though execution was parallel.
- A system is placed no earlier than one wave past the latest wave holding one of its ordering
  predecessors or an earlier system it conflicts with (ECS-32), so `Parallel` runs the systems in
  the order `Deterministic` runs them, only with more of them at once.
- **The ready queue (ECS-12d).** `Parallel` mode runs by edges, not waves. The plan cuts its
  order into segments at every system that takes the whole world; those run alone on the calling
  thread between segments, as their run conditions need. Within a segment each function system
  waits for its ordering predecessors and for the earlier systems in the order it conflicts with
  (the ECS-32 rule as edges, with any edge another path implies left out), and starts as soon as
  the last of them has finished, at its own `System::priority` (default `Normal`). Change ticks
  are fixed in schedule order before a segment starts, and the sync point applies in schedule
  order, so the finish order never changes the world. The waves are still planned; they are the
  diagnostic view `World::last_plan` reports, and the executor no longer runs by them.
- Parallel mode runs systems in the order Deterministic mode does, with more of them at once:
  a system that takes the whole world (`add_system*`, or an exclusive function system) counts as
  conflicting with every earlier system, so it keeps its schedule order against them all (PR #706
  review, B1); function systems keep their order where their access conflicts.
- If a system or a run condition panics, every taken system body and run condition is put back
  before the panic reaches the caller, so a world whose caller catches the panic keeps running its
  real systems (ECS-26). What the panicking run buffered (its commands and events, or the changes
  an `add_system*` system deferred) is dropped, so half a run never applies; what it changed in
  the world directly stays. The systems that finished before the panic, in that wave or an
  earlier one, keep their commands: they apply in schedule order at the start of the next sync
  point, ahead of anything those systems buffer on their next run, with the entities reserved
  during the run. A later panic in the same system does not drop them. At a sync point, a system's changes that
  panic part-way stop there, and the systems after it stay pending for the next sync point.
  A panic is an error path: after a caught panic, Parallel and Deterministic mode can differ
  (Deterministic stops at the panicking system, while Parallel finishes the systems already
  running, whose commands are kept, and starts no more; ECS-12d), so a schedule run that panicked counts as a failed run, and the two modes
  are only promised to match on runs that did not panic.
- **Sets** (ECS-12a): a system joins any number of named sets (`System::in_set`,
  `World::add_to_set` by name), and a set is ordered before or after systems and sets and
  nested in another (`World::configure_set`). A set is a start and an end node in the graph, so
  ordering two sets costs two edges, not one per pair of members. A schedule with no sets plans
  the order it planned before sets. `World::schedule_report` lists every **ambiguity** (two
  systems that conflict with no order between them, direct or through sets, so insertion order
  decides), every anchor that names nothing, and every order cycle; `World::allow_ambiguity`
  silences a pair. Function systems are judged by their parameters; a system that takes the
  whole world (`add_system*` or an exclusive system) by the names it declares in `reads` and
  `writes`, not as conflicting with everything, since that would report every pair it is in.
  `World::run_set(label, set)` runs one set's members alone, in the order a full run gives them
  (ECS-12b), for re-simulation.
  The report goes to agents through `ecs_schedule`. A Deterministic world refuses to run a
  schedule with an ambiguity or an order cycle, panicking with `EcsError::Ambiguous` or
  `EcsError::OrderCycle`'s text, which names every pair or cycle (ECS-12e); a Parallel world only
  reports them. `World::check_schedule(label)` gives the same answer without running, and
  `World::chain(label, names)` pins systems already added in an order by name.
- **Fixed-step schedules**: `Tick` runs 0..N times per frame driven by `TickClock` from the
  kernel (accumulator pattern, max catch-up of 4 ticks before slowing time).
- **Deterministic mode** forces ambiguities to be errors, iterates archetypes in creation order and
  rows in table order, and assigns entity indices from a deterministic allocator (no thread-local
  reservation races). Parallelism remains, because disjoint access cannot change results.

### Frame timeline

```text
Frame N:
  PreTick  (input sampling, network receive)            critical priority
  Tick x k (fixed: gameplay, physics step, AI, netcode)  k = 0..4
  PostTick (transform propagation, events cleanup)
  Extract  (render/audio/UI copy read-only data)         then next frame's PreTick may start
  Frame    (variable-rate: camera, cosmetic, UI logic)
```

`Extract` is the only schedule where the render world may read the main world; afterwards the
main world is free to mutate, enabling the CPU pipelining described in the README (§8).

### Multiple worlds

Worlds share the global `ComponentRegistry` (type IDs are process-wide) but nothing else. A server
and client world in the same process (PIE, listen server) communicate only through the network
layer (loopback transport), which keeps PIE behaviour identical to real networking.

### Memory

- Columns allocate from `euc_memory` with tag `MemTag::Ecs`; the budget is tracked per world.
- Command buffers use the kernel's per-thread `FrameAllocator` and are reset each frame.
- Despawned rows are reclaimed immediately; empty archetype tables keep their chunks for reuse
  until `World::shrink_to_fit` (called on level transitions or memory pressure events).

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Entities ----------
/// Generational handle. Copy, 8 bytes, niche-optimised so Option<Entity> is 8 bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct Entity { index: u32, generation: NonZeroU32 }

impl Entity {
    pub const PLACEHOLDER: Entity;
    pub fn index(self) -> u32;
    pub fn generation(self) -> u32;
    pub fn to_bits(self) -> u64;
    pub fn from_bits(bits: u64) -> Option<Entity>;
}

/// Persistent identity of a placed or saved entity. Stable across sessions, saves and source
/// files; `Entity` is not. Assigned once, never reused.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct EntityGuid(pub u64);

// ---------- Components and resources ----------
/// Plain data attached to entities. Derive also registers reflection metadata.
pub trait Component: Send + Sync + 'static {
    const STORAGE: StorageKind = StorageKind::Table;
    /// Hooks run at sync points; must not perform structural changes directly.
    fn on_add(_ctx: HookContext) {}
    fn on_remove(_ctx: HookContext) {}
}

pub enum StorageKind { Table, Sparse }

/// World-level singleton.
pub trait Resource: Send + Sync + 'static {}

/// A group of components spawned together.
pub trait Bundle: Send + Sync + 'static {
    fn component_ids(registry: &mut ComponentRegistry, out: &mut impl FnMut(ComponentId));
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ComponentId(u32);

// ---------- World ----------
pub struct World { /* storage, registry handle, resources, change tick */ }

impl World {
    pub fn new(desc: WorldDesc) -> World;
    pub fn id(&self) -> WorldId;

    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> EntityMut<'_>;
    pub fn despawn(&mut self, entity: Entity) -> Result<(), EcsError>;
    pub fn entity(&self, entity: Entity) -> Result<EntityRef<'_>, EcsError>;
    pub fn entity_mut(&mut self, entity: Entity) -> Result<EntityMut<'_>, EcsError>;
    /// Loaded entity with this persistent identity, if any.
    pub fn entity_by_guid(&self, guid: EntityGuid) -> Option<Entity>;
    pub fn get<C: Component>(&self, entity: Entity) -> Option<&C>;

    pub fn insert_resource<R: Resource>(&mut self, value: R);
    pub fn resource<R: Resource>(&self) -> Option<&R>;
    pub fn resource_mut<R: Resource>(&mut self) -> Option<Mut<'_, R>>;
    pub fn remove_resource<R: Resource>(&mut self) -> Option<R>;

    pub fn query<Q: QueryData, F: QueryFilter>(&mut self) -> QueryState<Q, F>;
    pub fn run_schedule(&mut self, label: impl ScheduleLabel);
    pub fn change_tick(&self) -> ChangeTick;

    /// Reflection-based dynamic access (editor, agents, scripting).
    pub fn reflect_component(&self, entity: Entity, type_id: ComponentId) -> Option<&dyn Reflect>;
    pub fn apply_patch(&mut self, entity: Entity, patch: &Patch) -> Result<(), EcsError>;

    /// Rollback column snapshots (ECS-10).
    pub fn capture_columns(&self, set: &RollbackSet) -> Result<ColumnSnapshot, EcsError>;
    pub fn capture_columns_into(&self, set: &RollbackSet, snap: &mut ColumnSnapshot)
        -> Result<(), EcsError>;
    pub fn restore_columns(&mut self, snap: &ColumnSnapshot) -> Result<ColumnRestore, EcsError>;
    /// Whole-world rollback (ECS-23).
    pub fn capture_world(&self, set: &WorldRollbackSet) -> Result<WorldSnapshot, EcsError>;
    pub fn capture_world_into(&self, set: &WorldRollbackSet, snap: &mut WorldSnapshot)
        -> Result<(), EcsError>;
    pub fn restore_world(&mut self, snap: &WorldSnapshot) -> Result<WorldRestore, EcsError>;
    /// Bumped by every restore that changes the allocator.
    pub fn timeline(&self) -> u64;
    pub fn shrink_to_fit(&mut self);
}

pub struct WorldDesc {
    pub kind: WorldKind,              // Client, Server, Editor, Preview, Headless
    pub deterministic: bool,
    pub memory_budget_bytes: u64,
}

// ---------- Queries ----------
pub struct Query<'w, 's, Q: QueryData, F: QueryFilter = ()> { /* ... */ }

impl<'w, 's, Q: QueryData, F: QueryFilter> Query<'w, 's, Q, F> {
    pub fn iter(&self) -> QueryIter<'_, 's, Q::ReadOnly, F>;
    pub fn iter_mut(&mut self) -> QueryIter<'_, 's, Q, F>;
    /// Splits by chunk into kernel jobs. `batch` = minimum rows per job.
    pub fn par_iter_mut(&mut self) -> ParQueryIter<'_, 's, Q, F>;
    pub fn get(&self, e: Entity) -> Result<Q::ReadOnlyItem<'_>, QueryError>;
    pub fn get_mut(&mut self, e: Entity) -> Result<Q::Item<'_>, QueryError>;
    pub fn get_many_mut<const N: usize>(&mut self, es: [Entity; N]) -> Result<[Q::Item<'_>; N], QueryError>;
    pub fn single(&self) -> Result<Q::ReadOnlyItem<'_>, QueryError>;
    pub fn count(&self) -> usize;
}

pub struct With<T>(PhantomData<T>);
pub struct Without<T>(PhantomData<T>);
pub struct Added<T>(PhantomData<T>);
pub struct Changed<T>(PhantomData<T>);

/// Mutable access guard that marks change ticks on first write.
pub struct Mut<'a, T> { /* value, ticks */ }

// ---------- Commands and events ----------
pub struct Commands<'w, 's> { /* per-thread buffer */ }

impl Commands<'_, '_> {
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> EntityCommands<'_>;
    pub fn entity(&mut self, e: Entity) -> EntityCommands<'_>;
    pub fn insert_resource<R: Resource>(&mut self, value: R);
    pub fn add(&mut self, command: impl Command);
}

pub trait Command: Send + 'static { fn apply(self, world: &mut World); }

pub struct Events<T: Event> { /* double buffer */ }
pub trait Event: Send + Sync + 'static {}
pub struct EventReader<'w, 's, T: Event> { /* cursor */ }
pub struct EventWriter<'w, T: Event> { /* ... */ }

// ---------- Systems and schedules ----------
pub trait System: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn access(&self) -> &Access;
    /// Safety contract handled by scheduler: never called concurrently with a conflicting system.
    fn run(&mut self, world: WorldCell<'_>);
}

pub trait IntoSystem<Params> { type System: System; fn into_system(self) -> Self::System; }

pub struct Schedule { /* graph, executor config */ }

impl Schedule {
    pub fn new(label: impl ScheduleLabel) -> Schedule;
    pub fn add_systems<M>(&mut self, systems: impl IntoSystemConfigs<M>) -> &mut Self;
    pub fn configure_sets(&mut self, sets: impl IntoSystemSetConfigs) -> &mut Self;
    // Built (ECS-12a) on `World`, not a `Schedule` object: sets are named labels
    // (`SystemSet::new("gameplay.simulate")`), configured per schedule with
    // `World::configure_set(label, set).before(..).after(..).in_set(parent)`, and
    // `World::schedule_report(label)` lists ambiguities, anchors that name nothing and cycles.
    pub fn set_executor(&mut self, kind: ExecutorKind) -> &mut Self; // Parallel, SingleThreaded, Deterministic
    pub fn graph(&self) -> ScheduleGraphReport;                       // for diagnostics and agents
}

/// Built-in schedule labels.
pub enum CoreSchedule { Startup, PreTick, Tick, PostTick, Extract, Frame, Shutdown }

// Ordering and conditions (builder style):
//   app.add_systems(CoreSchedule::Tick,
//       (apply_input, move_characters.after(apply_input), fire_weapons)
//           .in_set(SystemSet::new("gameplay.simulate"))
//           .run_if(in_state(MatchState::Live)));

// ---------- Relations ----------
#[derive(Component, Reflect, Clone, Copy)]
pub struct ChildOf(pub Entity);

#[derive(Component, Reflect, Default)]
pub struct Children(SmallVec<[Entity; 8]>);

pub enum DespawnPolicy { Cascade, Orphan, Forbid }
pub trait RelationKind: 'static {
    const NAME: &'static str;            // unique per world; orders kinds
    const ON_DESPAWN: DespawnPolicy;     // what despawning a target does to its sources
}
pub struct Relation<R: RelationKind> { target: Entity, _kind: PhantomData<fn() -> R> } // new, target
pub struct Related<R: RelationKind> { sources: Vec<Entity>, _kind: PhantomData<fn() -> R> } // sources
impl World {
    pub fn target<R: RelationKind>(&self, source: Entity) -> Option<Entity>;
    pub fn sources<R: RelationKind>(&self, target: Entity) -> &[Entity];
    pub fn relations_of(&self, source: Entity) -> impl Iterator<Item = (&'static str, Entity)> + '_;
    pub fn relations_to(&self, target: Entity) -> impl Iterator<Item = (&'static str, &[Entity])> + '_;
    pub fn register_relation<R: RelationKind>(&mut self);
}
impl WorldRollbackSetBuilder { pub fn relation<R: RelationKind>(self) -> Self; }

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum EcsError {
    #[error("entity {0:?} does not exist or was despawned")]
    NoSuchEntity(Entity),
    #[error("component {0} not registered")]
    UnregisteredComponent(&'static str),
    #[error("snapshot schema mismatch: {0}")]
    SnapshotMismatch(String),
    #[error("ECS memory budget exceeded for world {world:?}")]
    BudgetExceeded { world: WorldId },
}
```

> **Resolution (delegated review, 2026-10-29).** Built as `World::guid_entity(&self, EntityGuid) -> Option<Entity>`, as ECS-09 names it, matching `body_entity`. The sketch's `entity_by_guid` and the world-editor and world-partition rows that name it mean this function. Assignment is `World::assign_guid(&mut self, Entity, EntityGuid) -> Result<(), EcsError>`, refusing with `DuplicateGuid { guid, holder }`, `GuidAlreadySet { entity, guid }` and `ReservedGuid`. `Component` gains `const MUTABLE: bool = true`. `EntityGuid` sets it to `false`, so `get_mut`, `&mut T` queries and `map_parallel` do not compile for it. Its `Reflect` is hand-written, and its reflected and text form is 16 lowercase hex digits. See `reviews/ecs09-design-decision.md`.
>
> **Resolution (delegated review, 2026-10-29).** Not built yet. ECS-09 adds a crate-private hook table (`check`, `on_insert`, `on_remove`, `reset`, keyed by `TypeId`) that maintains the `EntityGuid` index. `ChildOf` moves onto it in ECS-16. The public hooks in this sketch remain the target and are ECS-17, which fills the same table. Public hooks will be infallible. Refusal stays an engine-internal `check`.
>
> **Resolution (Decision Maker, 2026-12-18).** Built (ECS-13) as above, per `reviews/ecs13-ruling.md`: `Relation<R>` on the source and `Related<R>`, the engine-kept reverse index, on the target, both immutable and kept on the hook table; one target per kind (several are ECS-44); `RelationKind` gains `NAME` and drops the `Send + Sync` bound (the marker is never stored). The hierarchy stays `ChildOf`/`Children` and appears in `relations_of` and `relations_to` as kind `"ChildOf"` with `Cascade`. `EcsError` gains `RelationToSelf { relation, entity }` and `DespawnForbidden { relation, target, source_entity }`. World snapshots carry relations since ECS-43.
>
> **Resolution (delegated review, 2026-11-06).** Built (ECS-16, done) as `ChildOf(pub Entity)` and `Children(pub Vec<Entity>)`, both immutable (`MUTABLE = false`) and kept on the hook table: `ChildOf`'s hooks link and unlink the parent on insert, replace, remove and despawn, and its `check` refuses a dead parent (`EcsError::Dead`) and a self or descendant parent (`EcsError::HierarchyCycle`). `Children` is sorted by entity index, an order for determinism only, and a public insert of it is refused (`EcsError::EngineMaintained`). World snapshots carry the hierarchy as a built-in `ChildOf` column. See `reviews/ecs16-expansion-review.md`.

Example system (what gameplay code looks like):

```rust
fn integrate_velocity(
    clock: Res<TickClock>,
    mut q: Query<(&mut Transform, &Velocity), Without<Sleeping>>,
) {
    let dt = clock.tick_dt() as f32;
    q.par_iter_mut().for_each(|(mut t, v)| {
        t.translation += v.linear * dt;
    });
}
```

## Data formats and schemas

- **Component schemas**: generated from `euc_reflect` as JSON Schema per component, exported by
  `xtask schema` and served via the agent surface. Field attributes (`#[reflect(range = 0.0..=1.0, unit = "m")]`)
  appear in the schema.
- **WorldSnapshot (binary)**: header `{magic "MSNP", version u16, schema_hash u64, tick u64, entity_count u32}`,
  then per archetype: component ID list (stable type names hashed to u64), entity bit list, column
  blobs in `euc_reflect` fast binary encoding, zstd-compressed per archetype. Used for tests,
  replays, PIE start state and agent repro bundles.
- **WorldSnapshot (text)**: RON for small debug captures and golden tests (diff-friendly).
- **Entity templates**: RON/asset form of a bundle (component values by type name), loaded via
  [asset-pipeline](../assets/asset-pipeline.md); prefabs build on templates.
- **Schedule graph export**: JSON `{systems:[{name, set, access:{reads,writes}, before, after}], conflicts:[...]}`
  and DOT for visualisation.
- **CVars owned**: `ecs.par_min_batch` (default 1024), (fixed-step catch-up is the kernel's `kernel.max_catchup_ticks`),
  `ecs.deterministic` (default false; forced true in replays/tests), `ecs.debug_access_checks`
  (default true in debug builds).

## Integration points

| Module | ECS consumes | ECS provides |
|---|---|---|
| [runtime-kernel](runtime-kernel.md) | `JobSystem`, `Scope`, `TaskPriority`, `TickClock`, `FrameLoop`, `EnginePlugin` | Schedules registered as `FramePhase` callbacks; the `App` builder adds ECS plugins |
| [memory](memory.md) | `FrameAllocator`, `MemTag::Ecs`, `MemoryBudget`, `MemoryPressure` events | Per-world budget reports |
| [reflection](reflection.md) | `Reflect`, `TypeRegistry`, `Patch`, binary serializer | `ComponentId` ↔ `TypeInfo` mapping; component registration feeds the type registry |
| [diagnostics](diagnostics.md) | `tracing` spans, `Metrics`, `BudgetMonitor` | Per-system timings, entity/archetype counts |
| [replication](../networking/replication.md) | — | `Changed<T>` ticks, `Replicated` component metadata via reflection, deterministic entity mapping hooks |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | — | Fast component snapshot/restore of selected columns (a `RollbackSet` with a scope marker, ECS-10) for rollback; whole-world capture and restore (`WorldRollbackSet`, ECS-23) for `RollbackSession` |
| [renderer](../rendering/renderer.md), [audio-engine](../audio/audio-engine.md), [ui-runtime](../gameplay/ui-runtime.md) | — | `Extract` schedule with read-only main-world access |
| [world-partition](../world/world-partition.md) | — | Bulk spawn/despawn of cell contents via batched commands (`spawn_batch`); `EntityGuid` for cell source files and patch logs |
| [scripting](../gameplay/scripting.md) | — | Dynamic (reflection-based) queries and component access; state preservation across hot reload via snapshots |
| editor-shell (studio), world-editor (studio) | — | `EditorWorld`, change ticks for live inspector, `apply_patch` for undo; `EntityGuid` and `entity_by_guid` for picking and selection |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` (via `euc_agent_surface`, `tools` only) | ECS commands and queries (see Agent surface) |
| [verification](../ai-tooling/verification.md) | — | Deterministic mode, snapshot hashing for golden/determinism tests, benchmark worlds |

**Interface requests**: none. Kernel must expose a scoped parallel-for over index ranges
(`Scope::for_each_chunk`) with a caller-provided batch size; this is in the kernel spec.

## Performance budgets

Measured on the console-baseline reference machine (README §2.1) unless stated. Benchmarks live
in `euc_ecs/benches` and run as perf gates in CI on a fixed runner class.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Linear iteration, 1M entities, 2 components (read A, write B, 32 B each) | ≤ 0.35 ms on 1 core | 0.6 ms | `bench_iter_simple` |
| Parallel iteration, same, 14 workers | ≤ 0.06 ms | 0.12 ms | `bench_par_iter_simple` |
| Spawn 100k entities (5 components) via batched commands | ≤ 3 ms | 6 ms | `bench_spawn_batch` |
| Despawn 100k entities | ≤ 2 ms | 4 ms | `bench_despawn_batch` |
| Despawn 100k entities (5 components, all tracked for removal records) | ≤ 2.5 ms | 4 ms | `bench_despawn_tracked` |
| Add/remove one table component (archetype move), per op | ≤ 60 ns | 120 ns | `bench_archetype_move` |
| Sparse tag add/remove, per op | ≤ 15 ns | 30 ns | `bench_sparse_toggle` |
| Random `get` by Entity (cache-cold), per op | ≤ 25 ns | 50 ns | `bench_random_get` |
| Scheduler overhead per system per run | ≤ 1.5 µs | 3 µs | `bench_schedule_500_systems` |
| Schedule with 500 systems, empty bodies | ≤ 0.5 ms per tick (parallel) | 1 ms | same |
| Change detection overhead on mutable iteration | ≤ 5% vs no tracking | 10% | `bench_change_ticks` |
| Change iteration by `ComponentId` (`changed_since`), one component on 100k entities in 8 archetypes, 1% changed | ≤ 0.05 ms on 1 core | 0.1 ms | `bench_changed_since` |
| Snapshot 100k entities × 6 components (binary, uncompressed) | ≤ 4 ms | 8 ms | `bench_snapshot` |
| Restore selected predicted columns (2k entities × 4 comps) for rollback | ≤ 0.1 ms | 0.2 ms | `bench_rollback_restore` |
| Capture a rollback set, 10k entities × 8 components, into a reused snapshot | ≤ 0.25 ms | 0.5 ms | `bench_rollback_capture_10k_x8` |
| Restore a rollback set, 10k entities × 8 components, every value changed and 1% gaining or losing one | ≤ 1.0 ms | 2.0 ms | `bench_rollback_restore_10k_x8` |
| Whole-world rollback of a P1-scale world (2k entities): one restore, then 8 ticks with a capture before each | ≤ 1.0 ms | 2.0 ms | `bench_world_rollback_8` |
| Capture a P1-scale world (2k entities) into a reused whole-world snapshot | ≤ 0.05 ms | 0.1 ms | `bench_world_capture_p1` |
| Relate, retarget and unrelate, 100k sources over 1,000 targets, per op | ≤ 150 ns | 300 ns | `bench_relation_link` |
| Despawn 1,000 targets with 100 `Cascade` sources each (101k entities) | ≤ 3 ms | 6 ms | `bench_relation_cascade_despawn` |
| Memory overhead per entity (excluding component data) | ≤ 24 B | 32 B | `ecs.memory` metric |
| Flagship world scale | 2M live entities client-side, 500k server shard | — | soak test |

Engine-level context: the README allots ≤ 5 ms CPU critical path to simulation at 60 fps; ECS
overhead (scheduling, commands, change detection) must stay ≤ 10% of that (0.5 ms).

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bevy_ecs` | latest stable (0.x; verify at implementation time) | 1 | Bootstrap the whole ECS in P1–P2 behind our `euc_ecs` API: archetype + sparse storage, queries, change detection, schedules, commands, observers | Executor uses its own task pool (we need kernel jobs and priorities); deterministic mode is partial; 32-bit change ticks with periodic checks; no chunked columns; snapshot/rollback not built in; API churn between releases | Wrap behind `euc_ecs` traits from day one so consumers never import Bevy types. Fork in P2 to plug in the kernel executor and priorities. Replace storage and scheduler in-house by P4 (v2) to get chunked columns, deterministic executor, fast column snapshots for netcode rollback, and per-world memory budgets. Why: netcode rollback and the 2M-entity flagship target need control over layout and scheduling |
| `hecs` | latest stable | 0 (reference only) | Minimal archetype ECS useful for reading and microbenchmarks | No scheduler, no change detection | Use as a baseline in benches to keep our iteration speed honest |
| `flecs` (C, via study) | v4 | Reference | Design reference for relations, pairs, and query caching | C library; FFI not wanted in core | Borrow relation and query-cache ideas for v3 relations |
| `smallvec`, `hashbrown`, `fixedbitset` | latest stable | 0 | Children lists, archetype maps, access bitsets | None significant | Keep |
| `loom` | latest stable | 0 | Model-checking the lock-free entity reservation and command queues | Test-only | Keep |
| `criterion` / `divan` | latest stable | 0 | Benchmarks | None | Keep |

If `bevy_ecs` licensing or API changes make wrapping impractical, start directly with the in-house
v2 design; the API sketch above is designed so either path fits behind it.

## Everything needed to be fully operational

- **Kernel integration**: executor backed by `euc_kernel` jobs with priorities; fixed-step loop from `TickClock`.
- **Reflection integration**: `#[derive(Component)]` also derives/requires `Reflect`; registry sync on hot reload.
- **Macros crate** (`euc_ecs_macros`): `Component`, `Resource`, `Bundle`, `Event`, `SystemSet`, `ScheduleLabel` derives with good compile errors (agents read them).
- **Standard plugin** (`EcsPlugin`) adding core schedules, transform hierarchy hooks, and diagnostics.
- **Benchmark worlds**: `bench_worlds` module generating the standard synthetic worlds deterministically from a seed.
- **Editor tooling**: entity inspector (via reflection), archetype browser, system graph viewer with conflict highlighting, per-system timing panel (editor-shell (studio) panels using the agent surface data).
- **Debug overlay**: live entity/archetype counts and top-10 slowest systems ([diagnostics](diagnostics.md)).
- **Docs**: rustdoc on every public item with an example; `AGENT.md` in the crate summarising invariants below.
- **CI gates**: unit + property + loom + Miri (on `unsafe` modules) + perf benches against baselines.
- **Agent surface** registered and covered by tests.

### Definition of done (v1, P1)

- [ ] All 19 "What to build" items exist, behind the API in this doc (v1 may be backed by the wrapped crate).
- [ ] Core schedules run on kernel jobs; parallel and deterministic executors selectable at runtime.
- [ ] Snapshots round-trip for all reflected components (binary and RON).
- [ ] All perf budgets met at "hard limit" level; "target" level tracked.
- [ ] Miri clean on storage and command modules; loom clean on entity reservation.
- [ ] System graph and conflict reports visible in the editor and through the agent surface.
- [ ] P1 arcade game runs entirely on this ECS with no direct use of third-party ECS types outside `euc_ecs`.

v2 (P4) adds: in-house storage and scheduler, rollback-grade column snapshots, all "target" budgets met.
v3 (P7) adds: flagship-scale soak (2M entities, 1 hour, no budget violations), relations v3.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Entity alloc/free/generation, archetype moves, sparse sets, events lifetime, commands ordering | 100% of listed behaviours covered; line coverage ≥ 90% for storage and scheduler modules |
| Property (`proptest`) | Random sequences of spawn/insert/remove/despawn against a naive `HashMap<Entity, HashMap<TypeId, Box<dyn Any>>>` model; query results must match the model | 10k cases per CI run, 1M nightly; zero divergences |
| Property | Change detection: a system sees `Changed<T>` iff a write happened since its last run | Zero false negatives; false positives only after documented tick clamp |
| Concurrency | `loom` models for entity reservation and per-thread command buffers | All interleavings pass |
| UB | Miri on storage, query iteration, `get_many_mut` | Clean |
| Scheduler | Random system sets with random access; assert no two conflicting systems overlap (instrumented executor records intervals) | Zero overlaps in 100k randomised schedules |
| Determinism | Run benchmark world + scripted gameplay for 10k ticks twice in deterministic mode with different worker counts (1, 4, 14); compare snapshot hashes each tick | Bit-identical hashes |
| Snapshot | Round-trip snapshot/restore for every registered component type | Equal by reflection compare |
| Golden | Schedule graph JSON for the standard engine plugin set | Matches approved golden; diffs require human approval |
| Perf | Bench suite above | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Soak | 1-hour run of flagship-scale synthetic world with churn | No memory growth > 1% after warm-up; no budget violations |
| Fuzz | `cargo fuzz` on snapshot deserialisation and patch application | 1 CPU-hour per night, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: create `euc_ecs` with the public types from this doc as stubs; compile-only. Context: this doc's API sketch, workspace conventions.
2. **Wrapped v1**: implement the API over the bootstrap crate (Tier 1), with adapters for systems/queries. Gate: P1 sample systems compile and run; unit tests pass.
3. **Kernel executor**: plug scheduling into `euc_kernel` jobs and priorities. Context: kernel spec `JobSystem`/`Scope`. Gate: scheduler overlap test, perf scheduler budget.
4. **Reflection bridge**: component registration → `TypeRegistry`; dynamic access; patches. Gate: snapshot round-trip tests.
5. **Snapshots and determinism mode**. Gate: determinism test across worker counts.
6. **Diagnostics and agent surface**. Gate: agent surface contract tests.
7. **Editor panels** (separate task in editor crate, consuming the agent surface).
8. **v2 storage** (P3–P4): chunked SoA tables, archetype graph, sparse sets, location index, behind the same API. Gate: property tests vs model + all perf targets. Split per sub-component (allocator, tables, sparse, queries, commands), one agent each, integrated by a lead agent.
9. **v2 scheduler**: DAG builder, ambiguity detection, ready-queue executor, deterministic executor.
10. **Rollback snapshots** for netcode with the netcode team's benchmark.

### Context to give agents

- This doc, the kernel/memory/reflection API sections, the crate's `AGENT.md`, the property-test
  model, and the benchmark baselines.
- For storage tasks: the "Storage model" and "Change detection" subsections verbatim.

### Invariants to put in every prompt

1. A system never runs concurrently with a system whose access conflicts with it.
2. Structural changes (spawn/despawn/insert/remove) only happen at sync points.
3. `Entity` handles are never reused with the same generation within one timeline; a whole-world restore can re-issue an id from a rolled-back future, and bumps `World::timeline` when it changes the allocator (ECS-23).
4. Command application order is deterministic: system order, then submission order.
5. No allocation on the iteration hot path; command buffers use frame allocators.
6. No third-party ECS type appears in the public API.
7. All `unsafe` has a `// SAFETY:` comment and a Miri or loom test touching it.

### Known traps for agents

- "Fixing" borrow-checker errors in query code with `unsafe` aliasing instead of correct access splitting; reviewers must check every new `unsafe`.
- Marking changes on read paths (deref-mut on `Mut<T>` when only reading).
- Introducing `HashMap` iteration order into anything that affects simulation order.
- Optimising a benchmark by special-casing its shape (gates include randomised variants).
- Silently relaxing ambiguity errors to warnings to make tests pass.

### Human review required

- Any `unsafe` change, public API change, scheduler conflict rules, determinism rules, and
  relaxation of perf budgets.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `ecs.` namespace. All
commands take a `world` argument (`client`, `server`, `editor`, or a `WorldId`). Mutating commands
require the `world.write` permission scope and are recorded in the audit log.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `ecs.list_worlds` | — | `[{id, kind, entity_count, deterministic}]` | None |
| `ecs.query` | `{world, with: [type], without: [type], changed_since?: tick, limit, offset}` | `{entities: [{entity, components: {type: json}}], total}` | None |
| `ecs.get` | `{world, entity, components?: [type]}` | `{type: json}` | None |
| `ecs.set` | `{world, entity, type, value_or_patch}` | `{ok, change_tick}` | Writes component (validated against JSON Schema) |
| `ecs.spawn` | `{world, template_asset? , components?: {type: json}}` | `{entity}` | Spawns at next sync point |
| `ecs.despawn` | `{world, entity}` | `{ok}` | Despawns at next sync point |
| `ecs.schema` | `{type}` | JSON Schema | None |
| `ecs.list_components` | — | `[{type, storage, size, schema_ref}]` | None |
| `ecs.schedule_graph` | `{schedule}` | Schedule graph JSON (see Data formats) | None |
| `ecs.system_timings` | `{world, frames: n}` | `[{system, mean_us, p99_us}]` | None |
| `ecs.step` | `{world, schedule: "Tick", count}` | `{tick}` | Advances a paused headless world |
| `ecs.snapshot` | `{world, filter?}` | `{snapshot_id, hash}` | Stores snapshot in session |
| `ecs.restore` | `{world, snapshot_id}` | `{ok}` | Replaces world state |
| `ecs.diff` | `{snapshot_a, snapshot_b}` | Structured diff by entity/component | None |

Invariants exposed to agents (`ecs.invariants`): the seven invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P2 | Wrapped bootstrap crate behind `euc_ecs` API; kernel-backed executor; reflection bridge; snapshots; agent surface | Any of: rollback restore budget missed in P3 netcode work; deterministic mode gaps; scheduler overhead > budget at 500 systems |
| v2 | P3–P4 | In-house chunked storage, deterministic scheduler, rollback-grade column snapshots, per-world budgets | Flagship-scale soak shows > 10% ECS overhead or memory overhead > 32 B/entity |
| v3 | P5–P7 | Relations v3 (pairs, wildcard queries), GPU-mirrored columns for GPU scene and crowds, cross-shard entity handoff support for server meshing, compile-time schedule verification exported for agents | — (10-year target) |

10-year notes: expect agents to generate thousands of systems per game; the scheduler must stay
O(systems) to build and give precise, machine-readable explanations of conflicts so agents can fix
ordering without human help.

## Risks and open questions

- **Wrapping cost of the bootstrap crate.** System-parameter machinery is hard to wrap without
  re-exporting its types. Mitigation: v1 may re-export via type aliases inside `euc_ecs` only;
  a lint (`xtask check-deps`) forbids importing the bootstrap crate anywhere else.
- **Determinism vs throughput.** Deterministic executor may cost parallelism. Mitigation: keep
  parallel execution of disjoint systems; only forbid ambiguous pairs. Measure in P3.
- **Sparse vs table choice by agents.** Wrong storage kind hurts perf. Mitigation: diagnostics flags
  components with > 5% archetype-move churn and suggests `Sparse`.
- **Huge archetype counts** from combinatorial tags (thousands of archetypes) slow query caches.
  Mitigation: archetype count metric with budget (≤ 4,096 per world); sparse tags.
- **Hot reload with changed component layouts.** Mitigation: snapshot via reflection, migrate with
  `euc_reflect` migrations, restore; reject reload if migration missing.
- **Open question**: should GPU-resident component mirrors (v3) live in `euc_ecs` or in
  `euc_renderer`'s GPU scene? Current lean: renderer owns GPU data; ECS provides change streams.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ECS-D1 | Archetype tables as default storage, sparse sets opt-in | Fast bulk iteration (most systems) with an escape hatch for churn | Sparse-set only (slower iteration); archetype only (expensive tag toggles) |
| ECS-D2 | 64-bit `Entity` (32 index + 32 generation) | 4B live slots, generation overflow practically impossible | 32-bit packed (too few bits at flagship scale) |
| ECS-D3 | 16 KB chunked columns | Cache- and job-friendly split unit; avoids huge reallocations | Single contiguous Vec per column |
| ECS-D4 | Structural changes only at sync points via commands | Safe parallelism without locks; deterministic ordering | Locked direct mutation |
| ECS-D5 | Change ticks per row per column | Precise change streams for replication, extraction and editor | Per-archetype dirty flags (too coarse) |
| ECS-D6 | Process-wide component registry, per-world storage | Same IDs in client/server/editor worlds simplify snapshots and PIE | Per-world registries |
| ECS-D7 | Bootstrap with a wrapped open-source ECS, replace by v2 | Ship P1 quickly; keep the option to own layout and scheduling | Build from scratch first (slow); depend on third-party ECS forever (blocks rollback and determinism needs) |
| ECS-D8 | PIE client/server worlds talk only through loopback networking | PIE matches real network behaviour | Shared-world shortcuts (hide netcode bugs) |
